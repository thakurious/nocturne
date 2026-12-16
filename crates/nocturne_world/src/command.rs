//! Typed JSON command/event bus with strict boundary validation and a zero-dependency JSON codec.
//!
//! Every command is validated before any mutation happens, so a rejected command never leaves
//! partial state behind. Errors carry a machine-readable `code` plus `expected` and `hint` text.

use glam::{Quat, Vec3};

use crate::entity::{
    Bounds, ColliderRef, EntityId, Kind, LightNode, MeshRef, Name, Tags, Transform, Velocity, World,
    WorldStats,
};

pub const MAX_STEP_TICKS: u32 = 10_000;
pub const MAX_STEP_DT: f32 = 1.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandError {
    pub code: String,
    pub message: String,
    pub expected: String,
    pub hint: String,
}

impl CommandError {
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        expected: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            expected: expected.into(),
            hint: hint.into(),
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"code\":");
        push_json_string(&mut out, &self.code);
        out.push_str(",\"message\":");
        push_json_string(&mut out, &self.message);
        out.push_str(",\"expected\":");
        push_json_string(&mut out, &self.expected);
        out.push_str(",\"hint\":");
        push_json_string(&mut out, &self.hint);
        out.push('}');
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WorldEvent {
    Spawned { entity: EntityId },
    Despawned { entity: EntityId },
    TransformSet { entity: EntityId },
    VelocitySet { entity: EntityId },
    Stepped { ticks: u32, dt: f32, entities_moved: usize },
}

impl WorldEvent {
    pub fn name(&self) -> &'static str {
        match self {
            WorldEvent::Spawned { .. } => "spawned",
            WorldEvent::Despawned { .. } => "despawned",
            WorldEvent::TransformSet { .. } => "transform_set",
            WorldEvent::VelocitySet { .. } => "velocity_set",
            WorldEvent::Stepped { .. } => "stepped",
        }
    }

    pub fn to_json(&self) -> String {
        match self {
            WorldEvent::Spawned { entity } => {
                format!("{{\"event\":\"spawned\",\"entity\":{}}}", entity_json(*entity))
            }
            WorldEvent::Despawned { entity } => {
                format!("{{\"event\":\"despawned\",\"entity\":{}}}", entity_json(*entity))
            }
            WorldEvent::TransformSet { entity } => {
                format!("{{\"event\":\"transform_set\",\"entity\":{}}}", entity_json(*entity))
            }
            WorldEvent::VelocitySet { entity } => {
                format!("{{\"event\":\"velocity_set\",\"entity\":{}}}", entity_json(*entity))
            }
            WorldEvent::Stepped { ticks, dt, entities_moved } => format!(
                "{{\"event\":\"stepped\",\"ticks\":{ticks},\"dt\":{},\"entities_moved\":{entities_moved}}}",
                json_f32(*dt)
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandResult {
    pub ok: bool,
    pub value_json: String,
    pub events: Vec<WorldEvent>,
    pub error: Option<CommandError>,
}

impl CommandResult {
    pub fn success(value_json: impl Into<String>, events: Vec<WorldEvent>) -> Self {
        Self { ok: true, value_json: value_json.into(), events, error: None }
    }

    pub fn failure(error: CommandError) -> Self {
        Self { ok: false, value_json: "null".into(), events: Vec::new(), error: Some(error) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Spawn {
        name: Option<String>,
        kind: Option<String>,
        transform: Option<Transform>,
        velocity: Option<Vec3>,
        bounds: Option<Vec3>,
        tags: Option<Vec<String>>,
        light: Option<LightNode>,
        mesh: Option<String>,
        collider: Option<String>,
    },
    Despawn {
        entity: EntityId,
    },
    SetTransform {
        entity: EntityId,
        pos: Option<Vec3>,
        rot: Option<Quat>,
        scale: Option<Vec3>,
    },
    SetVelocity {
        entity: EntityId,
        velocity: Vec3,
    },
    Step {
        ticks: u32,
        dt: f32,
    },
    QueryEntity {
        entity: EntityId,
    },
    ListEntities,
    WorldStats,
}

/// Typed JSON command/event bus facade around [`handle_command_json`].
#[derive(Clone, Copy, Debug, Default)]
pub struct CommandBus;

impl CommandBus {
    pub fn new() -> Self {
        Self
    }

    pub fn handle_command(&mut self, world: &mut World, json_str: &str) -> CommandResult {
        handle_command_json(world, json_str)
    }
}

/// Execute a validated typed [`Command`] against `world`.
pub fn handle_command(world: &mut World, command: &Command) -> CommandResult {
    match command {
        Command::Spawn { name, kind, transform, velocity, bounds, tags, light, mesh, collider } => {
            let mut normalized = Transform::IDENTITY;
            if let Some(t) = transform {
                match validate_transform(t) {
                    Ok(t) => normalized = t,
                    Err(e) => return CommandResult::failure(e),
                }
            }
            if let Some(v) = velocity {
                if let Err(e) = validate_vec3(*v, "velocity") {
                    return CommandResult::failure(e);
                }
            }
            if let Some(b) = bounds {
                if let Err(e) = validate_bounds(*b) {
                    return CommandResult::failure(e);
                }
            }
            if let Some(l) = light {
                if let Err(e) = validate_light(l) {
                    return CommandResult::failure(e);
                }
            }
            let id = world.spawn();
            if let Some(n) = name {
                world.insert(id, Name(n.clone()));
            }
            if let Some(k) = kind {
                world.insert(id, Kind(k.clone()));
            }
            world.insert(id, normalized);
            if let Some(v) = velocity {
                world.insert(id, Velocity(*v));
            }
            if let Some(b) = bounds {
                world.insert(id, Bounds::new(*b));
            }
            if let Some(t) = tags {
                world.insert(id, Tags(t.clone()));
            }
            if let Some(l) = light {
                world.insert(id, l.clone());
            }
            if let Some(m) = mesh {
                world.insert(id, MeshRef(m.clone()));
            }
            if let Some(c) = collider {
                world.insert(id, ColliderRef(c.clone()));
            }
            CommandResult::success(
                format!("{{\"entity\":{}}}", entity_json(id)),
                vec![WorldEvent::Spawned { entity: id }],
            )
        }
        Command::Despawn { entity } => {
            if let Err(e) = validate_entity(world, *entity) {
                return CommandResult::failure(e);
            }
            world.despawn(*entity);
            CommandResult::success(
                format!("{{\"despawned\":true,\"entity\":{}}}", entity_json(*entity)),
                vec![WorldEvent::Despawned { entity: *entity }],
            )
        }
        Command::SetTransform { entity, pos, rot, scale } => {
            if let Err(e) = validate_entity(world, *entity) {
                return CommandResult::failure(e);
            }
            let mut next = world.get::<Transform>(*entity).copied().unwrap_or_default();
            if let Some(p) = pos {
                if let Err(e) = validate_vec3(*p, "pos") {
                    return CommandResult::failure(e);
                }
                next.pos = *p;
            }
            if let Some(q) = rot {
                match validate_quat(*q) {
                    Ok(q) => next.rot = q,
                    Err(e) => return CommandResult::failure(e),
                }
            }
            if let Some(s) = scale {
                if let Err(e) = validate_scale(*s) {
                    return CommandResult::failure(e);
                }
                next.scale = *s;
            }
            match validate_transform(&next) {
                Ok(t) => next = t,
                Err(e) => return CommandResult::failure(e),
            }
            world.insert(*entity, next);
            CommandResult::success(
                entity_detail_json(world, *entity),
                vec![WorldEvent::TransformSet { entity: *entity }],
            )
        }
        Command::SetVelocity { entity, velocity } => {
            if let Err(e) = validate_entity(world, *entity) {
                return CommandResult::failure(e);
            }
            if let Err(e) = validate_vec3(*velocity, "velocity") {
                return CommandResult::failure(e);
            }
            world.insert(*entity, Velocity(*velocity));
            CommandResult::success(
                entity_detail_json(world, *entity),
                vec![WorldEvent::VelocitySet { entity: *entity }],
            )
        }
        Command::Step { ticks, dt } => {
            if let Err(e) = validate_step(*ticks, *dt) {
                return CommandResult::failure(e);
            }
            let mut moved = 0usize;
            for _ in 0..*ticks {
                moved = world.integrate_velocity(*dt);
            }
            CommandResult::success(
                format!(
                    "{{\"ticks\":{},\"dt\":{},\"entities_moved\":{}}}",
                    ticks,
                    json_f32(*dt),
                    moved
                ),
                vec![WorldEvent::Stepped { ticks: *ticks, dt: *dt, entities_moved: moved }],
            )
        }
        Command::QueryEntity { entity } => {
            if let Err(e) = validate_entity(world, *entity) {
                return CommandResult::failure(e);
            }
            CommandResult::success(entity_detail_json(world, *entity), Vec::new())
        }
        Command::ListEntities => {
            let mut out = String::from("[");
            for (i, id) in world.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&entity_detail_json(world, id));
            }
            out.push(']');
            CommandResult::success(out, Vec::new())
        }
        Command::WorldStats => {
            CommandResult::success(world.stats().to_json(), Vec::new())
        }
    }
}

/// Parse and execute one JSON command string.
pub fn handle_command_json(world: &mut World, json_str: &str) -> CommandResult {
    let value = match parse_json(json_str) {
        Ok(v) => v,
        Err(msg) => {
            return CommandResult::failure(CommandError::new(
                "malformed_json",
                format!("command is not valid JSON: {msg}"),
                "a JSON object such as {\"cmd\":\"world_stats\"}",
                "check quotes, commas, brackets and trailing text",
            ));
        }
    };
    let command = match parse_command_value(&value) {
        Ok(c) => c,
        Err(e) => return CommandResult::failure(e),
    };
    handle_command(world, &command)
}

/// Parse one command from a JSON string without executing it.
pub fn parse_command_json(json_str: &str) -> Result<Command, CommandError> {
    let value = parse_json(json_str).map_err(|msg| {
        CommandError::new(
            "malformed_json",
            format!("command is not valid JSON: {msg}"),
            "a JSON object such as {\"cmd\":\"world_stats\"}",
            "check quotes, commas, brackets and trailing text",
        )
    })?;
    parse_command_value(&value)
}

/// Parse one command from an already-decoded JSON value.
pub fn parse_command_value(value: &JsonValue) -> Result<Command, CommandError> {
    let pairs = match value {
        JsonValue::Obj(pairs) => pairs,
        _ => {
            return Err(CommandError::new(
                "invalid_command",
                "command must be a JSON object",
                "an object with a string \"cmd\" field",
                "wrap the command as {\"cmd\":\"...\"}",
            ));
        }
    };
    let cmd_value = match obj_get(pairs, "cmd").or_else(|| obj_get(pairs, "command")) {
        Some(v) => v,
        None => {
            return Err(CommandError::new(
                "missing_field",
                "command object has no \"cmd\" field",
                "\"cmd\": \"spawn\" | \"despawn\" | \"set_transform\" | \"set_velocity\" | \"step\" | \"query_entity\" | \"list_entities\" | \"world_stats\"",
                "add a \"cmd\" string naming the command",
            ));
        }
    };
    let cmd_name = match cmd_value.as_str() {
        Some(s) => s,
        None => {
            return Err(CommandError::new(
                "invalid_field",
                "\"cmd\" must be a string",
                "\"cmd\": \"world_stats\"",
                "use a lowercase snake_case command name",
            ));
        }
    };
    match cmd_name.to_ascii_lowercase().as_str() {
        "spawn" => parse_spawn(pairs),
        "despawn" => Ok(Command::Despawn { entity: parse_entity_field(pairs, "entity")? }),
        "set_transform" => parse_set_transform(pairs),
        "set_velocity" => {
            let entity = parse_entity_field(pairs, "entity")?;
            let velocity = parse_required_vec3(pairs, "velocity", "set_velocity")?;
            Ok(Command::SetVelocity { entity, velocity })
        }
        "step" => {
            let ticks_value = obj_get(pairs, "ticks").ok_or_else(|| {
                CommandError::new(
                    "missing_field",
                    "step command has no \"ticks\" field",
                    "\"ticks\": integer in 0..=10000",
                    "include the number of fixed ticks to simulate",
                )
            })?;
            let ticks = parse_u32_strict(ticks_value).map_err(|msg| {
                CommandError::new(
                    "invalid_field",
                    format!("step \"ticks\" is invalid: {msg}"),
                    "integer in 0..=10000",
                    "use a non-negative whole number of ticks",
                )
            })?;
            let dt = match obj_get(pairs, "dt") {
                Some(v) => parse_f32_value(v).map_err(|msg| {
                    CommandError::new(
                        "invalid_field",
                        format!("step \"dt\" is invalid: {msg}"),
                        "positive finite seconds in (0, 1]",
                        "pass a number such as 0.016666668",
                    )
                })?,
                None => 1.0 / 60.0,
            };
            Ok(Command::Step { ticks, dt })
        }
        "query_entity" => Ok(Command::QueryEntity { entity: parse_entity_field(pairs, "entity")? }),
        "list_entities" => Ok(Command::ListEntities),
        "world_stats" => Ok(Command::WorldStats),
        other => Err(CommandError::new(
            "unknown_command",
            format!("unknown command name \"{other}\""),
            "\"spawn\", \"despawn\", \"set_transform\", \"set_velocity\", \"step\", \"query_entity\", \"list_entities\", or \"world_stats\"",
            "check spelling; command names are lowercase snake_case",
        )),
    }
}

fn parse_spawn(pairs: &[(String, JsonValue)]) -> Result<Command, CommandError> {
    let source = match obj_get(pairs, "transform") {
        Some(JsonValue::Obj(tp)) => tp.as_slice(),
        Some(_) => {
            return Err(CommandError::new(
                "invalid_field",
                "\"transform\" must be an object",
                "\"transform\": {\"pos\":[0,0,0],\"rot\":[0,0,0,1],\"scale\":[1,1,1]}",
                "put pos/rot/scale inside an object",
            ));
        }
        None => pairs,
    };
    let has_transform = obj_get(pairs, "transform").is_some()
        || obj_get(source, "pos").is_some()
        || obj_get(source, "rot").is_some()
        || obj_get(source, "scale").is_some();
    let transform = if has_transform {
        let mut t = Transform::IDENTITY;
        if let Some(v) = obj_get(source, "pos") {
            t.pos = parse_vec3_value(v, "pos")?;
        }
        if let Some(v) = obj_get(source, "rot") {
            t.rot = parse_quat_value(v, "rot")?;
        }
        if let Some(v) = obj_get(source, "scale") {
            t.scale = parse_vec3_value(v, "scale")?;
        }
        Some(t)
    } else {
        None
    };
    let name = parse_optional_string(pairs, "name")?;
    let kind = parse_optional_string(pairs, "kind")?;
    let mesh = parse_optional_string(pairs, "mesh")?;
    let collider = parse_optional_string(pairs, "collider")?;
    let velocity = match obj_get(pairs, "velocity") {
        Some(v) => Some(parse_vec3_value(v, "velocity")?),
        None => None,
    };
    let bounds = match obj_get(pairs, "bounds") {
        Some(v) => Some(parse_vec3_value(v, "bounds")?),
        None => None,
    };
    let tags = match obj_get(pairs, "tags") {
        Some(JsonValue::Arr(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item.as_str() {
                    Some(s) => out.push(s.to_string()),
                    None => {
                        return Err(CommandError::new(
                            "invalid_field",
                            "spawn \"tags\" must contain only strings",
                            "\"tags\": [\"solid\", \"prop\"]",
                            "replace non-string tag entries with strings",
                        ));
                    }
                }
            }
            Some(out)
        }
        Some(_) => {
            return Err(CommandError::new(
                "invalid_field",
                "spawn \"tags\" must be an array",
                "\"tags\": [\"solid\", \"prop\"]",
                "wrap tag names in square brackets",
            ));
        }
        None => None,
    };
    let light = match obj_get(pairs, "light") {
        Some(JsonValue::Obj(lp)) => Some(parse_light(lp)?),
        Some(JsonValue::Null) => None,
        Some(_) => {
            return Err(CommandError::new(
                "invalid_field",
                "spawn \"light\" must be an object",
                "{\"color\":[1,0.9,0.7],\"intensity\":1,\"radius\":8,\"casts_shadow\":false}",
                "describe the light as an object",
            ));
        }
        None => None,
    };
    Ok(Command::Spawn { name, kind, transform, velocity, bounds, tags, light, mesh, collider })
}

fn parse_set_transform(pairs: &[(String, JsonValue)]) -> Result<Command, CommandError> {
    let entity = parse_entity_field(pairs, "entity")?;
    let source = match obj_get(pairs, "transform") {
        Some(JsonValue::Obj(tp)) => tp.as_slice(),
        Some(_) => {
            return Err(CommandError::new(
                "invalid_field",
                "\"transform\" must be an object",
                "\"transform\": {\"pos\":[0,0,0]}",
                "put pos/rot/scale inside an object",
            ));
        }
        None => pairs,
    };
    let pos = match obj_get(source, "pos") {
        Some(v) => Some(parse_vec3_value(v, "pos")?),
        None => None,
    };
    let rot = match obj_get(source, "rot") {
        Some(v) => Some(parse_quat_value(v, "rot")?),
        None => None,
    };
    let scale = match obj_get(source, "scale") {
        Some(v) => Some(parse_vec3_value(v, "scale")?),
        None => None,
    };
    Ok(Command::SetTransform { entity, pos, rot, scale })
}

fn parse_light(pairs: &[(String, JsonValue)]) -> Result<LightNode, CommandError> {
    let color = match obj_get(pairs, "color") {
        Some(v) => {
            let c = parse_vec3_value(v, "light.color")?;
            [c.x, c.y, c.z]
        }
        None => [1.0, 1.0, 1.0],
    };
    let intensity = match obj_get(pairs, "intensity") {
        Some(v) => parse_f32_value(v).map_err(|m| {
            CommandError::new(
                "invalid_field",
                format!("light intensity is invalid: {m}"),
                "non-negative finite number",
                "use a value such as 1.0",
            )
        })?,
        None => 1.0,
    };
    let radius = match obj_get(pairs, "radius") {
        Some(v) => parse_f32_value(v).map_err(|m| {
            CommandError::new(
                "invalid_field",
                format!("light radius is invalid: {m}"),
                "positive finite number",
                "use a value such as 10.0",
            )
        })?,
        None => 10.0,
    };
    let casts_shadow = match obj_get(pairs, "casts_shadow") {
        Some(v) => v.as_bool().ok_or_else(|| {
            CommandError::new(
                "invalid_field",
                "light \"casts_shadow\" must be a boolean",
                "true or false",
                "use a JSON boolean",
            )
        })?,
        None => false,
    };
    Ok(LightNode { color, intensity, radius, casts_shadow })
}

fn parse_optional_string(
    pairs: &[(String, JsonValue)],
    key: &str,
) -> Result<Option<String>, CommandError> {
    match obj_get(pairs, key) {
        Some(JsonValue::Null) | None => Ok(None),
        Some(JsonValue::Str(s)) => Ok(Some(s.clone())),
        Some(_) => Err(CommandError::new(
            "invalid_field",
            format!("\"{key}\" must be a string"),
            format!("\"{key}\": \"value\""),
            "use a JSON string",
        )),
    }
}

fn parse_entity_field(
    pairs: &[(String, JsonValue)],
    key: &str,
) -> Result<EntityId, CommandError> {
    let value = obj_get(pairs, key).ok_or_else(|| {
        CommandError::new(
            "missing_field",
            format!("command has no \"{key}\" field"),
            "\"entity\": {\"index\":0,\"generation\":1} or [0,1]",
            "pass the entity handle returned by spawn",
        )
    })?;
    parse_entity_value(value)
}

fn parse_entity_value(value: &JsonValue) -> Result<EntityId, CommandError> {
    match value {
        JsonValue::Obj(pairs) => {
            let index_v = obj_get(pairs, "index").ok_or_else(|| {
                CommandError::new(
                    "invalid_entity",
                    "entity object has no \"index\"",
                    "{\"index\":0,\"generation\":1}",
                    "include both index and generation",
                )
            })?;
            let gen_v = obj_get(pairs, "generation").ok_or_else(|| {
                CommandError::new(
                    "invalid_entity",
                    "entity object has no \"generation\"",
                    "{\"index\":0,\"generation\":1}",
                    "include both index and generation",
                )
            })?;
            let index = parse_u32_strict(index_v).map_err(|m| {
                CommandError::new(
                    "invalid_entity",
                    format!("entity index invalid: {m}"),
                    "unsigned 32-bit integer index",
                    "use an integer index returned by spawn",
                )
            })?;
            let generation = parse_u32_strict(gen_v).map_err(|m| {
                CommandError::new(
                    "invalid_entity",
                    format!("entity generation invalid: {m}"),
                    "unsigned 32-bit integer generation",
                    "use an integer generation returned by spawn",
                )
            })?;
            Ok(EntityId::new(index, generation))
        }
        JsonValue::Arr(items) if items.len() == 2 => {
            let index = parse_u32_strict(&items[0]).map_err(|m| {
                CommandError::new(
                    "invalid_entity",
                    format!("entity index invalid: {m}"),
                    "[index, generation]",
                    "use two unsigned integers",
                )
            })?;
            let generation = parse_u32_strict(&items[1]).map_err(|m| {
                CommandError::new(
                    "invalid_entity",
                    format!("entity generation invalid: {m}"),
                    "[index, generation]",
                    "use two unsigned integers",
                )
            })?;
            Ok(EntityId::new(index, generation))
        }
        _ => Err(CommandError::new(
            "invalid_entity",
            "entity handle must be an object or [index, generation]",
            "{\"index\":0,\"generation\":1} or [0,1]",
            "copy the entity object returned by spawn",
        )),
    }
}

fn parse_required_vec3(
    pairs: &[(String, JsonValue)],
    key: &str,
    command: &str,
) -> Result<Vec3, CommandError> {
    let value = obj_get(pairs, key).ok_or_else(|| {
        CommandError::new(
            "missing_field",
            format!("{command} command has no \"{key}\" field"),
            format!("\"{key}\": [x, y, z]"),
            "provide a three-number vector",
        )
    })?;
    parse_vec3_value(value, key)
}

fn parse_vec3_value(value: &JsonValue, field: &str) -> Result<Vec3, CommandError> {
    let items = match value {
        JsonValue::Arr(items) if items.len() == 3 => items,
        _ => {
            return Err(CommandError::new(
                "invalid_field",
                format!("\"{field}\" must be an array of three numbers"),
                format!("\"{field}\": [x, y, z]"),
                "vectors are XYZ arrays with three finite numbers",
            ));
        }
    };
    let x = parse_f32_value(&items[0]).map_err(|m| vec_err(field, m))?;
    let y = parse_f32_value(&items[1]).map_err(|m| vec_err(field, m))?;
    let z = parse_f32_value(&items[2]).map_err(|m| vec_err(field, m))?;
    Ok(Vec3::new(x, y, z))
}

fn vec_err(field: &str, msg: String) -> CommandError {
    CommandError::new(
        "invalid_field",
        format!("\"{field}\" is invalid: {msg}"),
        format!("\"{field}\": [x, y, z] with finite numbers"),
        "replace non-numbers or non-finite values with finite numbers",
    )
}

fn parse_quat_value(value: &JsonValue, field: &str) -> Result<Quat, CommandError> {
    let items = match value {
        JsonValue::Arr(items) if items.len() == 4 => items,
        _ => {
            return Err(CommandError::new(
                "invalid_field",
                format!("\"{field}\" must be an array of four numbers"),
                format!("\"{field}\": [x, y, z, w]"),
                "rotations are unit quaternions in XY ZW order",
            ));
        }
    };
    let x = parse_f32_value(&items[0]).map_err(|m| vec_err(field, m))?;
    let y = parse_f32_value(&items[1]).map_err(|m| vec_err(field, m))?;
    let z = parse_f32_value(&items[2]).map_err(|m| vec_err(field, m))?;
    let w = parse_f32_value(&items[3]).map_err(|m| vec_err(field, m))?;
    Ok(Quat::from_xyzw(x, y, z, w))
}

fn parse_f32_value(value: &JsonValue) -> Result<f32, String> {
    match value {
        JsonValue::Num(n) => Ok(*n as f32),
        _ => Err("expected a number".into()),
    }
}

fn parse_u32_strict(value: &JsonValue) -> Result<u32, String> {
    match value {
        JsonValue::Num(n) => {
            if !n.is_finite() || n.fract() != 0.0 || *n < 0.0 || *n > u32::MAX as f64 {
                Err("expected a non-negative whole number within u32".into())
            } else {
                Ok(*n as u32)
            }
        }
        _ => Err("expected a number".into()),
    }
}

fn obj_get<'a>(pairs: &'a [(String, JsonValue)], key: &str) -> Option<&'a JsonValue> {
    pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

fn validate_entity(world: &World, entity: EntityId) -> Result<(), CommandError> {
    match world.generation_of(entity.index) {
        None => Err(CommandError::new(
            "unknown_entity",
            format!("entity {}:{} does not exist", entity.index, entity.generation),
            format!("an index in 0..{}", world.slot_count()),
            "spawn an entity first and reuse the returned handle",
        )),
        Some(current) if current != entity.generation => Err(CommandError::new(
            "stale_entity",
            format!(
                "entity {}:{} is stale (current generation is {current})",
                entity.index, entity.generation
            ),
            "the current generation returned by spawn",
            "despawned slots bump their generation; re-query list_entities for live handles",
        )),
        Some(_) if !world.is_alive(entity) => Err(CommandError::new(
            "dead_entity",
            format!("entity {}:{} was despawned", entity.index, entity.generation),
            "a live entity handle",
            "call spawn or list_entities to get a live entity",
        )),
        Some(_) => Ok(()),
    }
}

fn validate_vec3(v: Vec3, field: &str) -> Result<(), CommandError> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(CommandError::new(
            "non_finite",
            format!("\"{field}\" contains NaN or infinity"),
            "finite x, y, z numbers",
            "replace NaN/Inf with concrete finite coordinates",
        ))
    }
}

fn validate_scale(v: Vec3) -> Result<(), CommandError> {
    validate_vec3(v, "scale")?;
    if v.x > 0.0 && v.y > 0.0 && v.z > 0.0 {
        Ok(())
    } else {
        Err(CommandError::new(
            "invalid_scale",
            format!("scale {:?} must be strictly positive on every axis", v.to_array()),
            "x > 0, y > 0, z > 0 and finite",
            "use positive scale values such as [1, 1, 1]",
        ))
    }
}

fn validate_bounds(v: Vec3) -> Result<(), CommandError> {
    validate_vec3(v, "bounds")?;
    if v.x > 0.0 && v.y > 0.0 && v.z > 0.0 {
        Ok(())
    } else {
        Err(CommandError::new(
            "invalid_bounds",
            format!("bounds {:?} must be strictly positive on every axis", v.to_array()),
            "x > 0, y > 0, z > 0 and finite",
            "use positive half-extents such as [0.5, 0.5, 0.5]",
        ))
    }
}

fn validate_quat(q: Quat) -> Result<Quat, CommandError> {
    if !q.is_finite() || q.length_squared() <= 1.0e-12 {
        return Err(CommandError::new(
            "invalid_rotation",
            "rotation quaternion must be finite with non-zero length",
            "[x, y, z, w] unit quaternion such as [0, 0, 0, 1]",
            "normalise the quaternion before sending it",
        ));
    }
    Ok(q.normalize())
}

fn validate_transform(t: &Transform) -> Result<Transform, CommandError> {
    validate_vec3(t.pos, "pos")?;
    let rot = validate_quat(t.rot)?;
    validate_scale(t.scale)?;
    Ok(Transform { pos: t.pos, rot, scale: t.scale })
}

fn validate_light(l: &LightNode) -> Result<(), CommandError> {
    if !l.color.iter().all(|c| c.is_finite()) {
        return Err(CommandError::new(
            "non_finite",
            "light color contains NaN or infinity",
            "three finite color channel values",
            "use finite RGB values such as [1, 0.9, 0.7]",
        ));
    }
    if !l.intensity.is_finite() || l.intensity < 0.0 {
        return Err(CommandError::new(
            "invalid_light",
            format!("light intensity {} must be finite and non-negative", l.intensity),
            "intensity >= 0 and finite",
            "use 0 or a positive value",
        ));
    }
    if !l.radius.is_finite() || l.radius <= 0.0 {
        return Err(CommandError::new(
            "invalid_light",
            format!("light radius {} must be finite and positive", l.radius),
            "radius > 0 and finite",
            "use a positive radius in metres",
        ));
    }
    Ok(())
}

fn validate_step(ticks: u32, dt: f32) -> Result<(), CommandError> {
    if ticks > MAX_STEP_TICKS {
        return Err(CommandError::new(
            "out_of_range",
            format!("step ticks {ticks} exceeds the limit {MAX_STEP_TICKS}"),
            format!("ticks in 0..={MAX_STEP_TICKS}"),
            "split long simulations into multiple step commands",
        ));
    }
    if !dt.is_finite() {
        return Err(CommandError::new(
            "non_finite",
            "step dt is NaN or infinity",
            "finite dt in (0, 1]",
            "use a concrete timestep such as 1/60",
        ));
    }
    if dt <= 0.0 || dt > MAX_STEP_DT {
        return Err(CommandError::new(
            "invalid_dt",
            format!("step dt {dt} is outside the valid range"),
            format!("0 < dt <= {MAX_STEP_DT}"),
            "use a positive sub-second timestep such as 0.016666668",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// JSON formatting helpers
// ---------------------------------------------------------------------------

fn entity_json(id: EntityId) -> String {
    format!("{{\"index\":{},\"generation\":{}}}", id.index, id.generation)
}

fn entity_detail_json(world: &World, id: EntityId) -> String {
    let mut out = String::from("{\"entity\":");
    out.push_str(&entity_json(id));
    if let Some(name) = world.get::<Name>(id) {
        out.push_str(",\"name\":");
        push_json_string(&mut out, &name.0);
    }
    if let Some(kind) = world.get::<Kind>(id) {
        out.push_str(",\"kind\":");
        push_json_string(&mut out, &kind.0);
    }
    if let Some(t) = world.get::<Transform>(id) {
        out.push_str(",\"transform\":{\"pos\":");
        out.push_str(&vec3_json(t.pos));
        out.push_str(",\"rot\":");
        out.push_str(&format!(
            "[{},{},{},{}]",
            json_f32(t.rot.x),
            json_f32(t.rot.y),
            json_f32(t.rot.z),
            json_f32(t.rot.w)
        ));
        out.push_str(",\"scale\":");
        out.push_str(&vec3_json(t.scale));
        out.push('}');
    }
    if let Some(v) = world.get::<Velocity>(id) {
        out.push_str(",\"velocity\":");
        out.push_str(&vec3_json(v.0));
    }
    if let Some(b) = world.get::<Bounds>(id) {
        out.push_str(",\"bounds\":");
        out.push_str(&vec3_json(b.half_extents));
    }
    if let Some(tags) = world.get::<Tags>(id) {
        out.push_str(",\"tags\":[");
        for (i, tag) in tags.0.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, tag);
        }
        out.push(']');
    }
    if let Some(mesh) = world.get::<MeshRef>(id) {
        out.push_str(",\"mesh\":");
        push_json_string(&mut out, &mesh.0);
    }
    if let Some(collider) = world.get::<ColliderRef>(id) {
        out.push_str(",\"collider\":");
        push_json_string(&mut out, &collider.0);
    }
    if let Some(l) = world.get::<LightNode>(id) {
        out.push_str(",\"light\":{\"color\":[");
        out.push_str(&json_f32(l.color[0]));
        out.push(',');
        out.push_str(&json_f32(l.color[1]));
        out.push(',');
        out.push_str(&json_f32(l.color[2]));
        out.push_str("],\"intensity\":");
        out.push_str(&json_f32(l.intensity));
        out.push_str(",\"radius\":");
        out.push_str(&json_f32(l.radius));
        out.push_str(",\"casts_shadow\":");
        out.push_str(if l.casts_shadow { "true" } else { "false" });
        out.push('}');
    }
    out.push('}');
    out
}

fn vec3_json(v: Vec3) -> String {
    format!("[{},{},{}]", json_f32(v.x), json_f32(v.y), json_f32(v.z))
}

pub fn json_f32(v: f32) -> String {
    if !v.is_finite() {
        return "null".into();
    }
    if v == 0.0 {
        return "0.0".into();
    }
    if v.fract() == 0.0 && v.abs() < 1.0e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

pub fn json_f64(v: f64) -> String {
    if !v.is_finite() {
        return "null".into();
    }
    if v == 0.0 {
        return "0.0".into();
    }
    if v.fract() == 0.0 && v.abs() < 1.0e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

pub fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[derive(Clone, Debug, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JsonValue>),
    Obj(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Arr(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            JsonValue::Obj(pairs) => Some(pairs),
            _ => None,
        }
    }

    /// Serialise deterministically in insertion order, compact form.
    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    fn write_json(&self, out: &mut String) {
        match self {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsonValue::Num(n) => out.push_str(&json_f64(*n)),
            JsonValue::Str(s) => push_json_string(out, s),
            JsonValue::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_json(out);
                }
                out.push(']');
            }
            JsonValue::Obj(pairs) => {
                out.push('{');
                for (i, (key, value)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    push_json_string(out, key);
                    out.push(':');
                    value.write_json(out);
                }
                out.push('}');
            }
        }
    }
}

/// Parse a JSON document strictly (duplicate object keys, trailing text, depth > 64 rejected).
/// The tokens `NaN`, `Infinity` and `-Infinity` are decoded as non-finite numbers so command
/// validation can return a structured `non_finite` error instead of a generic parse failure.
pub fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut parser = JsonParser { s: input, bytes: input.as_bytes(), pos: 0 };
    parser.skip_ws();
    let value = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(format!("unexpected trailing characters at byte {}", parser.pos));
    }
    Ok(value)
}

struct JsonParser<'a> {
    s: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, String> {
        if depth > 64 {
            return Err("JSON nesting exceeds 64 levels".into());
        }
        self.skip_ws();
        let b = self.peek().ok_or_else(|| "unexpected end of JSON".to_string())?;
        match b {
            b'{' => self.parse_object(depth),
            b'[' => self.parse_array(depth),
            b'"' => Ok(JsonValue::Str(self.parse_string()?)),
            b't' => self.parse_literal("true", JsonValue::Bool(true)),
            b'f' => self.parse_literal("false", JsonValue::Bool(false)),
            b'n' => self.parse_literal("null", JsonValue::Null),
            b'N' => self.parse_literal("NaN", JsonValue::Num(f64::NAN)),
            b'I' => self.parse_literal("Infinity", JsonValue::Num(f64::INFINITY)),
            b'-' => {
                if self.s[self.pos..].starts_with("-Infinity") {
                    self.pos += "-Infinity".len();
                    Ok(JsonValue::Num(f64::NEG_INFINITY))
                } else {
                    self.parse_number()
                }
            }
            b'0'..=b'9' => self.parse_number(),
            _ => Err(format!("unexpected byte '{}' at byte {}", b as char, self.pos)),
        }
    }

    fn parse_literal(&mut self, lit: &str, value: JsonValue) -> Result<JsonValue, String> {
        if self.s[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(value)
        } else {
            Err(format!("invalid literal at byte {}", self.pos))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        self.skip_ws();
        let mut pairs: Vec<(String, JsonValue)> = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Obj(pairs));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!("expected object key string at byte {}", self.pos));
            }
            let key = self.parse_string()?;
            if pairs.iter().any(|(k, _)| *k == key) {
                return Err(format!("duplicate object key \"{key}\" at byte {}", self.pos));
            }
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' after object key at byte {}", self.pos));
            }
            self.pos += 1;
            let value = self.parse_value(depth + 1)?;
            pairs.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or '}}' in object at byte {}", self.pos)),
            }
        }
        Ok(JsonValue::Obj(pairs))
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Arr(items));
        }
        loop {
            let value = self.parse_value(depth + 1)?;
            items.push(value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or ']' in array at byte {}", self.pos)),
            }
        }
        Ok(JsonValue::Arr(items))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected string at byte {}", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let b = self.peek().ok_or_else(|| "unterminated string".to_string())?;
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self.peek().ok_or_else(|| "unterminated escape".to_string())?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if self.s[self.pos..].starts_with("\\u") {
                                    self.pos += 2;
                                    let low = self.parse_hex4()?;
                                    if (0xDC00..=0xDFFF).contains(&low) {
                                        let combined =
                                            0x10000 + (((code - 0xD800) << 10) | (low - 0xDC00));
                                        out.push(char::from_u32(combined).unwrap_or('\u{FFFD}'));
                                    } else {
                                        out.push('\u{FFFD}');
                                    }
                                } else {
                                    out.push('\u{FFFD}');
                                }
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                out.push('\u{FFFD}');
                            } else {
                                out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                            }
                        }
                        _ => return Err(format!("invalid escape '\\{}' at byte {}", esc as char, self.pos)),
                    }
                }
                0x00..=0x1f => {
                    return Err(format!("unescaped control character in string at byte {}", self.pos));
                }
                0x20..=0x7f => {
                    out.push(b as char);
                    self.pos += 1;
                }
                _ => {
                    let ch = self.s[self.pos..]
                        .chars()
                        .next()
                        .ok_or_else(|| "invalid UTF-8 in string".to_string())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("truncated \\u escape".into());
        }
        let mut value = 0u32;
        for i in 0..4 {
            let b = self.bytes[self.pos + i];
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (b - b'a' + 10) as u32,
                b'A'..=b'F' => (b - b'A' + 10) as u32,
                _ => return Err(format!("invalid hex digit at byte {}", self.pos + i)),
            };
            value = value * 16 + digit;
        }
        self.pos += 4;
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid number at byte {}", self.pos)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("expected digits after decimal point at byte {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("expected exponent digits at byte {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let text = &self.s[start..self.pos];
        let value: f64 = text.parse().map_err(|_| format!("cannot parse number \"{text}\""))?;
        Ok(JsonValue::Num(value))
    }
}

/// Convenience helper for CLI/tools that want JSON stats text without importing fields.
pub fn world_stats_json(world: &World) -> String {
    let stats: WorldStats = world.stats();
    stats.to_json()
}
