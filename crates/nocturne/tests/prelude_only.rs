use nocturne::prelude::*;

struct MinimalGame {
    ticks: u32,
    last_dt: f32,
}

impl Game for MinimalGame {
    fn name(&self) -> &str {
        "minimal"
    }

    fn tick(&mut self, world: &mut World, dt: f32) {
        self.ticks += 1;
        self.last_dt = dt;
        let cmd = r#"{"cmd":"step","ticks":1,"dt":0.016666668}"#;
        let result = CommandBus::new().handle_command(world, cmd);
        assert!(result.ok);
    }
}

#[test]
fn minimal_game_compiles_and_runs_using_only_prelude() {
    let mut world = World::new();
    let entity: EntityId = world.spawn();
    assert!(world.insert(entity, Transform::from_pos(Vec3::new(1.0, 2.0, 3.0))));
    world.insert(entity, nocturne::world::Velocity(Vec3::X));

    let mut game = MinimalGame { ticks: 0, last_dt: 0.0 };
    assert_eq!(game.name(), "minimal");
    game.tick(&mut world, 1.0 / 60.0);
    assert_eq!(game.ticks, 1);
    assert!((game.last_dt - 1.0 / 60.0).abs() < 1.0e-6);

    let r = game.on_command(&mut world, r#"{"cmd":"query_entity","entity":[0,1]}"#);
    assert!(r.ok, "{:?}", r.error);
    let pos = world.get::<Transform>(entity).unwrap().pos;
    assert!(pos.x > 1.0);

    // Reference the remaining prelude types so the facade's public surface is compile-checked.
    let sizes = [
        std::mem::size_of::<FixedStep>(),
        std::mem::size_of::<Camera>(),
        std::mem::size_of::<RenderSettings>(),
        std::mem::size_of::<QualityPreset>(),
        std::mem::size_of::<Environment>(),
        std::mem::size_of::<RenderFrame<'static>>(),
        std::mem::size_of::<WorldTerrain>(),
        std::mem::size_of::<TerrainBlueprint>(),
        std::mem::size_of::<FoliageBlueprint>(),
    ];
    assert!(sizes.iter().all(|&s| s > 0));
    let _step = FixedStep::new();
    let _settings = RenderSettings::preset(QualityPreset::High);
    let _v2 = Vec2::ZERO;
    let _q = Quat::IDENTITY;
    let _m = Mat4::IDENTITY;
}
