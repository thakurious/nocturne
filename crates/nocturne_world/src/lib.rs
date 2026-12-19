//! nocturne_world: lightweight deterministic entity/component world, unified scene description
//! and a strictly validated JSON command/event bus.
//!
//! No external ECS or serialization crates: the storage is a generational slot map with dense
//! `SparseSet<T>` columns, and commands are parsed/serialised by the hand-written JSON codec in
//! `command`. Library code never panics on bad input; command boundaries return structured errors.

pub mod anim_player;
pub mod command;
pub mod entity;
pub mod environment;
pub mod scene;
pub mod streaming;

pub use anim_player::AnimPlayer;

pub use command::{
    handle_command, handle_command_json, json_f32, json_f64, parse_command_json,
    parse_command_value, parse_json, push_json_string, world_stats_json, Command, CommandBus,
    CommandError, CommandResult, JsonValue, WorldEvent, MAX_STEP_DT, MAX_STEP_TICKS,
};
pub use entity::{
    Bounds, ColliderRef, Component, EntityId, Kind, LightComponent, LightNode, MeshRef, Name,
    SparseSet, TagSet, Tags, Transform, Velocity, World, WorldStats,
};
pub use environment::{
    ClimateProfile, EnvironmentController, Season, WeatherPreset, WorldEnvironmentSnapshot,
};
pub use scene::{EntitySpec, SceneDesc};
pub use streaming::{
    CellCoord, StreamLod, StreamingConfig, StreamingEvent, StreamingStats, WorldStreamer,
};

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};

    fn run(world: &mut World, json: &str) -> CommandResult {
        handle_command_json(world, json)
    }

    fn spawn_default(world: &mut World) -> EntityId {
        let id = world.spawn();
        world.insert(id, Transform::IDENTITY);
        id
    }

    #[test]
    fn generational_reuse_rejects_stale_handle() {
        let mut w = World::new();
        let a = spawn_default(&mut w);
        assert_eq!((a.index, a.generation), (0, 1));
        assert!(w.despawn(a));
        assert!(!w.is_alive(a));
        let b = spawn_default(&mut w);
        assert_eq!((b.index, b.generation), (0, 2));
        assert!(w.is_alive(b));
        assert!(!w.is_alive(a));
        assert!(w.get::<Transform>(a).is_none());
        assert!(w.insert(a, Name("ghost".into())) == false);
        assert!(!w.despawn(a));
    }

    #[test]
    fn component_insert_get_mut_remove_roundtrip() {
        let mut w = World::new();
        let id = w.spawn();
        assert!(w.insert(id, Transform::from_pos(Vec3::new(1.0, 2.0, 3.0))));
        assert!(w.insert(id, Name::new("hero")));
        assert!(w.insert(id, Velocity(Vec3::X)));
        assert_eq!(w.get::<Name>(id).map(|n| n.0.as_str()), Some("hero"));
        w.get_mut::<Transform>(id).unwrap().pos.y = 9.0;
        assert_eq!(w.get::<Transform>(id).unwrap().pos.y, 9.0);
        let removed = w.remove::<Velocity>(id).unwrap();
        assert_eq!(removed.0, Vec3::X);
        assert!(w.get::<Velocity>(id).is_none());
        assert!(w.despawn(id));
        assert!(w.get::<Transform>(id).is_none());
        assert!(w.get::<Name>(id).is_none());
    }

    #[test]
    fn sparse_set_swap_remove_keeps_other_entries_readable() {
        let mut set: SparseSet<u32> = SparseSet::new();
        set.insert(10, 100);
        set.insert(2, 200);
        set.insert(7, 700);
        assert_eq!(set.len(), 3);
        assert_eq!(set.remove(2), Some(200));
        assert_eq!(set.get(10), Some(&100));
        assert_eq!(set.get(7), Some(&700));
        assert_eq!(set.get(2), None);
        assert_eq!(set.remove(10), Some(100));
        assert_eq!(set.get(7), Some(&700));
        assert!(!set.contains(10));
    }

    #[test]
    fn deterministic_iteration_is_sorted_by_slot() {
        let mut w = World::new();
        let ids: Vec<EntityId> = (0..6).map(|_| spawn_default(&mut w)).collect();
        w.despawn(ids[1]);
        w.despawn(ids[4]);
        let again = spawn_default(&mut w);
        assert_eq!(again.index, 4);
        let seen: Vec<(u32, u32)> = w.iter().map(|e| (e.index, e.generation)).collect();
        assert_eq!(seen, vec![(0, 1), (2, 1), (3, 1), (4, 2), (5, 1)]);
    }

    #[test]
    fn despawn_mid_slot_reuse_keeps_generation_history() {
        let mut w = World::new();
        let a = spawn_default(&mut w);
        let b = spawn_default(&mut w);
        w.despawn(a);
        w.despawn(b);
        let c = spawn_default(&mut w);
        let d = spawn_default(&mut w);
        assert_eq!(c.index, 1);
        assert_eq!(c.generation, 2);
        assert_eq!(d.index, 0);
        assert_eq!(d.generation, 2);
        assert!(w.is_empty() == false);
        assert_eq!(w.len(), 2);
    }

    #[test]
    fn scene_apply_and_snapshot_roundtrip() {
        let mut scene = SceneDesc::new("village", 42).with_time_of_day(18.5);
        let spec = EntitySpec::new()
            .with_name("lantern")
            .with_kind("light")
            .with_transform(Transform::new(
                Vec3::new(2.0, 3.0, 4.0),
                Quat::from_rotation_y(0.5),
                Vec3::new(1.0, 2.0, 1.0),
            ));
        let mut spec = spec;
        spec.velocity = Some(Vec3::new(0.1, 0.0, -0.2));
        spec.bounds = Some(Vec3::new(0.5, 0.5, 0.5));
        spec.tags = Some(vec!["warm".into(), "porch".into()]);
        spec.mesh = Some("lantern.glb".into());
        spec.collider = Some("box".into());
        spec.light = Some(LightNode {
            color: [1.0, 0.8, 0.6],
            intensity: 4.0,
            radius: 12.0,
            casts_shadow: true,
        });
        scene.push(spec);
        scene.push(EntitySpec::new().with_name("marker"));

        let mut w = World::new();
        let ids = scene.apply_to(&mut w);
        assert_eq!(ids.len(), 2);
        let snap = scene.snapshot_named(&w);
        assert_eq!(snap, scene);

        let mut w2 = World::new();
        snap.apply_to(&mut w2);
        assert_eq!(SceneDesc::snapshot(&w2), SceneDesc::snapshot(&w));
    }

    #[test]
    fn scene_snapshot_ignores_previous_metadata_and_orders_by_slot() {
        let mut w = World::new();
        let a = w.spawn();
        w.insert(a, Name::new("a"));
        let b = w.spawn();
        w.insert(b, Name::new("b"));
        w.despawn(a);
        let c = w.spawn();
        w.insert(c, Name::new("c"));
        let snap = SceneDesc::snapshot(&w);
        assert_eq!(snap.name, "");
        let names: Vec<_> = snap.entities.iter().map(|e| e.name.clone().unwrap()).collect();
        assert_eq!(names, vec!["c", "b"]);
    }

    #[test]
    fn command_spawn_query_list_and_stats() {
        let mut w = World::new();
        let mut bus = CommandBus::new();
        let r = bus.handle_command(
            &mut w,
            r#"{"cmd":"spawn","name":"crate","kind":"prop","pos":[1,2,3],"scale":[2,2,2],"tags":["solid"],"mesh":"crate.glb","collider":"box"}"#,
        );
        assert!(r.ok, "{:?}", r.error);
        assert_eq!(r.events.len(), 1);
        assert!(r.value_json.contains("\"generation\":1"));

        let q = run(&mut w, r#"{"cmd":"query_entity","entity":[0,1]}"#);
        assert!(q.ok);
        assert!(q.value_json.contains("\"name\":\"crate\""));
        assert!(q.value_json.contains("\"pos\":[1.0,2.0,3.0]"));
        assert!(q.value_json.contains("\"mesh\":\"crate.glb\""));

        let list = run(&mut w, r#"{"cmd":"list_entities"}"#);
        assert!(list.ok);
        assert!(list.value_json.starts_with("[{\"entity\""));

        let stats = run(&mut w, r#"{"cmd":"world_stats"}"#);
        assert!(stats.ok);
        assert!(stats.value_json.contains("\"entities\":1"));
        assert!(stats.value_json.contains("\"transforms\":1"));
        assert_eq!(w.stats().entities, 1);
    }

    #[test]
    fn command_spawn_accepts_nested_transform_object() {
        let mut w = World::new();
        let r = run(
            &mut w,
            r#"{"cmd":"spawn","transform":{"pos":[4,5,6],"rot":[0,0,0,1],"scale":[1,1,1]}}"#,
        );
        assert!(r.ok);
        let id = EntityId::new(0, 1);
        assert_eq!(w.get::<Transform>(id).unwrap().pos, Vec3::new(4.0, 5.0, 6.0));
    }

    #[test]
    fn command_despawn_then_dead_and_stale_errors() {
        let mut w = World::new();
        spawn_default(&mut w);
        let r = run(&mut w, r#"{"cmd":"despawn","entity":{"index":0,"generation":1}}"#);
        assert!(r.ok);
        assert!(r.value_json.contains("\"despawned\":true"));

        let dead = run(&mut w, r#"{"cmd":"query_entity","entity":[0,1]}"#);
        assert!(!dead.ok);
        assert_eq!(dead.error.as_ref().unwrap().code, "dead_entity");
        assert!(!dead.error.as_ref().unwrap().hint.is_empty());

        spawn_default(&mut w);
        let stale = run(&mut w, r#"{"cmd":"despawn","entity":[0,1]}"#);
        assert!(!stale.ok);
        assert_eq!(stale.error.as_ref().unwrap().code, "stale_entity");

        let unknown = run(&mut w, r#"{"cmd":"query_entity","entity":[99,1]}"#);
        assert!(!unknown.ok);
        assert_eq!(unknown.error.as_ref().unwrap().code, "unknown_entity");
    }

    #[test]
    fn command_unknown_name_and_missing_cmd_errors() {
        let mut w = World::new();
        let unknown = run(&mut w, r#"{"cmd":"teleport"}"#);
        assert!(!unknown.ok);
        assert_eq!(unknown.error.as_ref().unwrap().code, "unknown_command");
        let missing = run(&mut w, r#"{"position":[1,2,3]}"#);
        assert!(!missing.ok);
        assert_eq!(missing.error.as_ref().unwrap().code, "missing_field");
        let not_obj = run(&mut w, r#"[1,2,3]"#);
        assert!(!not_obj.ok);
        assert_eq!(not_obj.error.as_ref().unwrap().code, "invalid_command");
    }

    #[test]
    fn command_malformed_json_error() {
        let mut w = World::new();
        for bad in ["{", "{\"cmd\":\"step\",}", "not json", "{\"cmd\":\"step\"} trailing"] {
            let r = run(&mut w, bad);
            assert!(!r.ok, "input {bad:?} should fail");
            assert_eq!(r.error.as_ref().unwrap().code, "malformed_json");
            assert_eq!(r.value_json, "null");
            assert!(r.events.is_empty());
        }
    }

    #[test]
    fn command_nan_and_infinity_rejected_without_panic() {
        let mut w = World::new();
        let nan_pos = run(&mut w, r#"{"cmd":"spawn","pos":[NaN,0,0]}"#);
        assert!(!nan_pos.ok);
        assert_eq!(nan_pos.error.as_ref().unwrap().code, "non_finite");
        assert_eq!(w.len(), 0, "failed spawn must not leave an entity behind");

        let inf_scale = run(&mut w, r#"{"cmd":"spawn","pos":[0,0,0],"scale":[Infinity,1,1]}"#);
        assert!(!inf_scale.ok);
        assert!(!inf_scale.ok && inf_scale.error.unwrap().code == "non_finite");

        let neg_inf_dt = run(&mut w, r#"{"cmd":"step","ticks":1,"dt":-Infinity}"#);
        assert!(!neg_inf_dt.ok);
        assert_eq!(neg_inf_dt.error.as_ref().unwrap().code, "non_finite");

        assert!(run(&mut w, r#"{"cmd":"spawn"}"#).ok);
        let nan_vel = run(&mut w, r#"{"cmd":"set_velocity","entity":[0,1],"velocity":[0,NaN,0]}"#);
        assert!(!nan_vel.ok);
        assert_eq!(nan_vel.error.as_ref().unwrap().code, "non_finite");
    }

    #[test]
    fn command_scale_zero_and_negative_rejected() {
        let mut w = World::new();
        let zero = run(&mut w, r#"{"cmd":"spawn","scale":[1,0,1]}"#);
        assert!(!zero.ok);
        assert_eq!(zero.error.as_ref().unwrap().code, "invalid_scale");
        let neg = run(&mut w, r#"{"cmd":"spawn","scale":[1,-2,1]}"#);
        assert!(!neg.ok);
        assert_eq!(neg.error.as_ref().unwrap().code, "invalid_scale");
        assert_eq!(w.len(), 0);

        spawn_default(&mut w);
        let set_zero = run(&mut w, r#"{"cmd":"set_transform","entity":[0,1],"scale":[0,1,1]}"#);
        assert!(!set_zero.ok);
        assert_eq!(set_zero.error.as_ref().unwrap().code, "invalid_scale");
    }

    #[test]
    fn command_invalid_rotation_rejected_and_valid_rotation_normalized() {
        let mut w = World::new();
        let zero = run(&mut w, r#"{"cmd":"spawn","rot":[0,0,0,0]}"#);
        assert!(!zero.ok);
        assert_eq!(zero.error.as_ref().unwrap().code, "invalid_rotation");

        let scaled = run(&mut w, r#"{"cmd":"spawn","rot":[0,0,0,2]}"#);
        assert!(scaled.ok);
        let q = w.get::<Transform>(EntityId::new(0, 1)).unwrap().rot;
        assert!((q.length() - 1.0).abs() < 1.0e-6);
    }

    #[test]
    fn command_step_ticks_limit_and_dt_range() {
        let mut w = World::new();
        let too_many = run(&mut w, r#"{"cmd":"step","ticks":10001,"dt":0.016}"#);
        assert!(!too_many.ok);
        assert_eq!(too_many.error.as_ref().unwrap().code, "out_of_range");

        let zero_dt = run(&mut w, r#"{"cmd":"step","ticks":1,"dt":0}"#);
        assert!(!zero_dt.ok);
        assert_eq!(zero_dt.error.as_ref().unwrap().code, "invalid_dt");

        let neg_dt = run(&mut w, r#"{"cmd":"step","ticks":1,"dt":-0.1}"#);
        assert!(!neg_dt.ok);
        assert_eq!(neg_dt.error.as_ref().unwrap().code, "invalid_dt");

        let huge_dt = run(&mut w, r#"{"cmd":"step","ticks":1,"dt":2.0}"#);
        assert!(!huge_dt.ok);
        assert_eq!(huge_dt.error.as_ref().unwrap().code, "invalid_dt");

        let bad_ticks = run(&mut w, r#"{"cmd":"step","ticks":-1,"dt":0.016}"#);
        assert!(!bad_ticks.ok);
        assert_eq!(bad_ticks.error.as_ref().unwrap().code, "invalid_field");

        let ok = run(&mut w, r#"{"cmd":"step","ticks":10000,"dt":0.016}"#);
        assert!(ok.ok);
        assert!(ok.value_json.contains("\"ticks\":10000"));
    }

    #[test]
    fn fixed_step_velocity_integration_is_deterministic() {
        let script = [
            r#"{"cmd":"spawn","name":"mover","pos":[0,0,0],"velocity":[1.5,-2.0,0.25]}"#,
            r#"{"cmd":"spawn","name":"still","pos":[10,0,10]}"#,
            r#"{"cmd":"step","ticks":600,"dt":0.016666668}"#,
        ];
        let mut a = World::new();
        let mut b = World::new();
        for cmd in script {
            assert!(run(&mut a, cmd).ok);
            assert!(run(&mut b, cmd).ok);
        }
        let ta = a.get::<Transform>(EntityId::new(0, 1)).unwrap();
        let tb = b.get::<Transform>(EntityId::new(0, 1)).unwrap();
        assert_eq!(ta.pos.x.to_bits(), tb.pos.x.to_bits());
        assert_eq!(ta.pos.y.to_bits(), tb.pos.y.to_bits());
        assert!((ta.pos.y + 20.0).abs() < 1.0e-3);
        assert!((ta.pos.x - 15.0).abs() < 1.0e-3);
        let still = a.get::<Transform>(EntityId::new(1, 1)).unwrap();
        assert_eq!(still.pos, Vec3::new(10.0, 0.0, 10.0));
    }

    #[test]
    fn step_zero_ticks_is_noop() {
        let mut w = World::new();
        assert!(run(&mut w, r#"{"cmd":"spawn","pos":[1,2,3],"velocity":[5,5,5]}"#).ok);
        let r = run(&mut w, r#"{"cmd":"step","ticks":0,"dt":0.5}"#);
        assert!(r.ok);
        assert_eq!(
            w.get::<Transform>(EntityId::new(0, 1)).unwrap().pos,
            Vec3::new(1.0, 2.0, 3.0)
        );
    }

    #[test]
    fn set_transform_partial_update_preserves_other_fields() {
        let mut w = World::new();
        assert!(run(
            &mut w,
            r#"{"cmd":"spawn","pos":[1,2,3],"rot":[0,0,0,1],"scale":[2,2,2]}"#
        )
        .ok);
        let r = run(&mut w, r#"{"cmd":"set_transform","entity":[0,1],"pos":[7,8,9]}"#);
        assert!(r.ok, "{:?}", r.error);
        let t = *w.get::<Transform>(EntityId::new(0, 1)).unwrap();
        assert_eq!(t.pos, Vec3::new(7.0, 8.0, 9.0));
        assert_eq!(t.scale, Vec3::new(2.0, 2.0, 2.0));
        assert!((t.rot.length() - 1.0).abs() < 1.0e-6);
    }

    #[test]
    fn set_velocity_and_light_validation() {
        let mut w = World::new();
        assert!(run(
            &mut w,
            r#"{"cmd":"spawn","light":{"color":[1,0.5,0.25],"intensity":2,"radius":8,"casts_shadow":true}}"#
        )
        .ok);
        let id = EntityId::new(0, 1);
        let light = w.get::<LightNode>(id).unwrap();
        assert!(light.casts_shadow);
        assert_eq!(light.radius, 8.0);

        let v = run(&mut w, r#"{"cmd":"set_velocity","entity":[0,1],"velocity":[1,2,3]}"#);
        assert!(v.ok);
        assert_eq!(w.get::<Velocity>(id).unwrap().0, Vec3::new(1.0, 2.0, 3.0));

        let bad = run(&mut w, r#"{"cmd":"spawn","light":{"intensity":-1,"radius":3}}"#);
        assert!(!bad.ok);
        assert_eq!(bad.error.as_ref().unwrap().code, "invalid_light");
        let bad_radius = run(&mut w, r#"{"cmd":"spawn","light":{"intensity":1,"radius":0}}"#);
        assert!(!bad_radius.ok);
        assert_eq!(bad_radius.error.as_ref().unwrap().code, "invalid_light");
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn json_parser_handles_escapes_numbers_unicode_and_roundtrip() {
        let text = r#"{"a":"line\nquote\"slash\\","b":[1,-2.5,3e2,true,false,null],"c":{"\u0041":"\u00e9"}}"#;
        let v = parse_json(text).unwrap();
        assert_eq!(v.get("a").unwrap().as_str(), Some("line\nquote\"slash\\"));
        assert_eq!(v.get("b").unwrap().as_array().unwrap().len(), 6);
        let round = parse_json(&v.to_json_string()).unwrap();
        assert_eq!(round, v);
    }

    #[test]
    fn json_parser_rejects_duplicate_keys_bad_syntax_and_deep_nesting() {
        assert!(parse_json(r#"{"a":1,"a":2}"#).is_err());
        assert!(parse_json("[1,2,]").is_err());
        assert!(parse_json("01").is_err());
        assert!(parse_json("\"\\u12\"").is_err());
        let deep = format!("{}{}", "[".repeat(80), "]".repeat(80));
        assert!(parse_json(&deep).is_err());
    }

    #[test]
    fn parse_command_json_roundtrip_and_errors() {
        let cmd = parse_command_json(r#"{"cmd":"step","ticks":5,"dt":0.5}"#).unwrap();
        assert_eq!(cmd, Command::Step { ticks: 5, dt: 0.5 });
        let err = parse_command_json("{bad").unwrap_err();
        assert_eq!(err.code, "malformed_json");
        let err = parse_command_json(r#"{"cmd":123}"#).unwrap_err();
        assert_eq!(err.code, "invalid_field");
    }

    #[test]
    fn command_bus_default_is_usable_and_events_serialize() {
        let mut w = World::new();
        let mut bus = CommandBus::default();
        let r = bus.handle_command(&mut w, r#"{"cmd":"spawn","name":"a"}"#);
        assert!(r.ok);
        assert_eq!(r.events[0].name(), "spawned");
        let json = r.events[0].to_json();
        assert!(json.contains("\"event\":\"spawned\""));
        let r2 = bus.handle_command(&mut w, r#"{"cmd":"step","ticks":2,"dt":0.25}"#);
        assert_eq!(r2.events[0].name(), "stepped");
        assert!(r2.events[0].to_json().contains("\"ticks\":2"));
    }

    #[test]
    fn direct_typed_command_validates_before_mutation() {
        let mut w = World::new();
        let bad = Command::Spawn {
            name: Some("bad".into()),
            kind: None,
            transform: Some(Transform::new(Vec3::new(f32::NAN, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE)),
            velocity: None,
            bounds: None,
            tags: None,
            light: None,
            mesh: None,
            collider: None,
        };
        let r = handle_command(&mut w, &bad);
        assert!(!r.ok);
        assert_eq!(r.error.unwrap().code, "non_finite");
        assert_eq!(w.len(), 0);
    }

    #[test]
    fn anim_player_crud_iteration_despawn_cleanup_and_scene_roundtrip() {
        let mut w = World::new();
        let a = spawn_default(&mut w);
        let b = spawn_default(&mut w);
        let mut pa = AnimPlayer::new("warrior").with_clip("walk_forward");
        pa.set_float("speed", 2.0);
        pa.set_bool("grip", true);
        assert!(w.set_anim_player(a, pa.clone()));
        assert!(w.set_anim_player(b, AnimPlayer::new("wyvern")));
        assert!(!w.set_anim_player(EntityId::new(99, 1), AnimPlayer::new("ghost")));

        assert_eq!(w.anim_player(a).unwrap().graph_id, "warrior");
        assert_eq!(w.anim_player(a).unwrap().get_float("speed"), 2.0);
        assert!(w.anim_player(a).unwrap().get_bool("grip"));
        w.anim_player_mut(b).unwrap().set_float("phase", 0.4);
        assert_eq!(w.anim_player(b).unwrap().get_float("phase"), 0.4);
        assert_eq!(w.stats().anim_players, 2);

        let immut: Vec<(u32, String)> = w
            .anim_players_iter()
            .map(|(id, p)| (id.index, p.graph_id.clone()))
            .collect();
        assert_eq!(immut, vec![(0, "warrior".into()), (1, "wyvern".into())]);
        let mut count = 0usize;
        for (id, p) in w.anim_players_iter_mut() {
            p.time = id.index as f32 + 1.0;
            count += 1;
        }
        assert_eq!(count, 2);
        assert_eq!(w.anim_player(a).unwrap().time, 1.0);
        assert_eq!(w.anim_player(b).unwrap().time, 2.0);

        let scene = SceneDesc {
            name: "anim".into(),
            seed: 7,
            time_of_day: 12.0,
            entities: vec![
                EntitySpec::new()
                    .with_transform(Transform::from_pos(Vec3::new(1.0, 2.0, 3.0)))
                    .with_anim_player(pa.clone()),
            ],
        };
        let mut w2 = World::new();
        let ids = scene.apply_to(&mut w2);
        assert_eq!(w2.anim_player(ids[0]).unwrap(), &pa);
        assert_eq!(scene.snapshot_named(&w2), scene);

        let removed = w.remove_anim_player(a).unwrap();
        assert_eq!(removed.graph_id, "warrior");
        assert!(w.anim_player(a).is_none());
        assert!(w.despawn(b));
        assert_eq!(w.stats().anim_players, 0);
        assert_eq!(w.anim_players_iter().count(), 0);
        assert!(w.get::<AnimPlayer>(b).is_none());
    }

    #[test]
    fn stats_and_world_lifecycle_helpers() {
        let mut w = World::new();
        assert!(w.is_empty());
        let a = spawn_default(&mut w);
        let b = spawn_default(&mut w);
        assert_eq!(w.len(), 2);
        assert_eq!(w.slot_count(), 2);
        assert_eq!(w.generation_of(a.index), Some(1));
        assert_eq!(w.generation_of(99), None);
        w.despawn(b);
        assert_eq!(w.free_slot_count(), 1);
        let stats = w.stats();
        assert_eq!(stats.entities, 1);
        assert_eq!(stats.slots, 2);
        assert_eq!(stats.free_slots, 1);
        assert_eq!(stats.transforms, 1);
        assert_eq!(parse_json(&stats.to_json()).unwrap().get("entities").unwrap().as_f64(), Some(1.0));
    }
}
