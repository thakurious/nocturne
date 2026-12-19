//! nocturne: the single facade crate for games built on the Nocturne engine.
//!
//! Future games depend only on `nocturne` and import `nocturne::prelude::*`; each subsystem is
//! re-exported under its own module name so focused code can still reach `nocturne::render`,
//! `nocturne::world`, `nocturne::physics` and so on.

use std::collections::{BTreeMap, BTreeSet};

use nocturne_anim::{AnimGraph, AnimGraphContext, AnimNotifyKind, Clip};
use nocturne_rig::Skeleton;

pub use nocturne_core as core;
pub use nocturne_world as world;

pub use nocturne_physics as physics;
pub use nocturne_audio as audio;
pub use nocturne_procgen as procgen;
pub use nocturne_ai as ai;
pub use nocturne_render as render;
pub use nocturne_asset as asset;
pub use nocturne_ui as ui;
pub use nocturne_gameplay as gameplay;
pub use nocturne_terrain as terrain;
pub use nocturne_foliage as foliage;
pub use nocturne_platform as platform;
pub use nocturne_app as app;
pub use nocturne_cloth as cloth;
pub use nocturne_fracture as fracture;
pub use nocturne_vehicle as vehicle;
pub use nocturne_rig as rig;
pub use nocturne_anim as anim;

pub use glam;

/// Clean game hook trait. A minimal game only needs `name` and `tick`; command handling defaults
/// to the world crate's validated JSON command bus.
pub trait Game {
    fn name(&self) -> &str;

    fn tick(&mut self, world: &mut nocturne_world::World, dt: f32);

    fn on_command(
        &mut self,
        world: &mut nocturne_world::World,
        cmd_json: &str,
    ) -> nocturne_world::CommandResult {
        nocturne_world::handle_command_json(world, cmd_json)
    }
}

/// Essential types for writing a game against Nocturne.
pub mod prelude {
    pub use crate::core::time::FixedStep;
    pub use crate::foliage::FoliageBlueprint;
    pub use crate::render::{
        Camera, Environment, QualityPreset, RenderFrame, RenderSettings,
    };
    pub use crate::terrain::{TerrainBlueprint, WorldTerrain};
    pub use crate::world::{
        AnimPlayer, CommandBus, EntityId, Transform, World,
    };
    pub use crate::{step_world_anim_players, AnimWorldBridge, Game};
    pub use glam::{Mat4, Quat, Vec2, Vec3};
}

struct AnimGraphTemplate {
    skeleton: Skeleton,
    graph: AnimGraph,
    clips: BTreeMap<String, Clip>,
}

struct EntityAnimState {
    graph_id: String,
    skeleton: Skeleton,
    graph: AnimGraph,
    clips: BTreeMap<String, Clip>,
    clip_id: String,
}

/// Reusable bridge between [`nocturne_world::AnimPlayer`] entities and
/// `nocturne_anim` graphs/clips. Registered graphs are templates; every entity
/// keeps its own deterministic graph state (time, inertializer, warpers) so
/// multiple entities sharing a graph never interfere.
pub struct AnimWorldBridge {
    templates: BTreeMap<String, AnimGraphTemplate>,
    states: BTreeMap<nocturne_world::EntityId, EntityAnimState>,
}

impl Default for AnimWorldBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimWorldBridge {
    pub fn new() -> Self {
        Self { templates: BTreeMap::new(), states: BTreeMap::new() }
    }

    /// Register (or replace) a graph template under `graph_id`. Existing entity
    /// states for this id are discarded and rebuilt lazily on the next step.
    pub fn register_graph(
        &mut self,
        graph_id: impl Into<String>,
        skeleton: Skeleton,
        graph: AnimGraph,
    ) {
        let graph_id = graph_id.into();
        self.templates.insert(
            graph_id.clone(),
            AnimGraphTemplate { skeleton, graph, clips: BTreeMap::new() },
        );
        self.states.retain(|_, state| state.graph_id != graph_id);
    }

    /// Register a clip-driven graph (or add a clip to an existing `graph_id`).
    /// The skeleton supplies the joint layout; the clip is evaluated by an
    /// `AnimGraph` owned per entity.
    pub fn register_clip(
        &mut self,
        graph_id: impl Into<String>,
        clip_id: impl Into<String>,
        skeleton: Skeleton,
        clip: Clip,
    ) {
        let graph_id = graph_id.into();
        let clip_id = clip_id.into();
        let mut clip = clip;
        if clip.name.is_empty() {
            clip.name = clip_id.clone();
        }
        let template = self.templates.entry(graph_id.clone()).or_insert_with(|| {
            let mut graph = AnimGraph::new(&skeleton);
            graph.base_clip = Some(clip.clone());
            AnimGraphTemplate { skeleton: skeleton.clone(), graph, clips: BTreeMap::new() }
        });
        if template.graph.base_clip.is_none() {
            template.graph = AnimGraph::new(&template.skeleton).with_base_clip(clip.clone());
        }
        template.clips.insert(clip_id, clip);
        self.states.retain(|_, state| state.graph_id != graph_id);
    }

    /// Add or replace an alternate clip on an already registered graph.
    pub fn add_clip(&mut self, graph_id: &str, clip_id: impl Into<String>, clip: Clip) -> bool {
        let Some(template) = self.templates.get_mut(graph_id) else {
            return false;
        };
        template.clips.insert(clip_id.into(), clip);
        self.states.retain(|_, state| state.graph_id != graph_id);
        true
    }

    pub fn has_graph(&self, graph_id: &str) -> bool {
        self.templates.contains_key(graph_id)
    }

    /// Advance every live entity that has an [`AnimPlayer`] in deterministic
    /// slot order. Returns the number of stepped players.
    pub fn step_world(&mut self, world: &mut nocturne_world::World, dt: f32) -> usize {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let ids: Vec<nocturne_world::EntityId> =
            world.iter().filter(|id| world.anim_player(*id).is_some()).collect();
        let live: BTreeSet<nocturne_world::EntityId> = ids.iter().copied().collect();
        self.states.retain(|id, _| live.contains(id));

        let mut stepped = 0usize;
        for id in ids {
            let snapshot = {
                let Some(player) = world.anim_player(id) else { continue };
                (
                    player.graph_id.clone(),
                    player.clip_id.clone(),
                    player.speed,
                    player.paused,
                    player.looping,
                    player.root_motion,
                    player.blend_weight,
                    player.float_params.clone(),
                    player.bool_params.clone(),
                )
            };
            let (
                graph_id,
                clip_id_req,
                raw_speed,
                paused,
                looping,
                root_motion,
                blend_weight,
                float_params,
                bool_params,
            ) = snapshot;
            let speed = if raw_speed.is_finite() { raw_speed.clamp(0.0, 10.0) } else { 1.0 };
            let blend_weight = if blend_weight.is_finite() { blend_weight.clamp(0.0, 1.0) } else { 1.0 };

            let Some(template) = self.templates.get(&graph_id) else { continue };
            let need_new = self
                .states
                .get(&id)
                .map_or(true, |state| state.graph_id != graph_id);
            if need_new {
                self.states.insert(
                    id,
                    EntityAnimState {
                        graph_id: graph_id.clone(),
                        skeleton: template.skeleton.clone(),
                        graph: template.graph.clone(),
                        clips: template.clips.clone(),
                        clip_id: String::new(),
                    },
                );
            }
            let Some(state) = self.states.get_mut(&id) else { continue };

            if !clip_id_req.is_empty() && state.clips.contains_key(&clip_id_req) {
                if state.clip_id != clip_id_req {
                    if let Some(clip) = state.clips.get(&clip_id_req).cloned() {
                        state.graph.set_base_clip(&state.skeleton, clip, dt, 0.0);
                        state.clip_id = clip_id_req;
                    }
                }
            } else if state.clip_id.is_empty() {
                if let Some(base) = state.graph.base_clip.as_ref() {
                    state.clip_id = base.name.clone();
                }
            }
            if let Some(base) = state.graph.base_clip.as_mut() {
                base.looping = looping;
            }

            let effective_dt = if paused { 0.0 } else { dt * speed };
            let mut ctx = AnimGraphContext::new(effective_dt);
            for (name, value) in &float_params {
                let w = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
                ctx.layer_weights.insert(name.clone(), w);
                ctx.additive_weights.insert(name.clone(), w);
            }
            for (name, value) in &bool_params {
                if name == "two_handed_grip" {
                    ctx.two_handed_grip = Some(*value);
                }
            }

            let out = state.graph.evaluate(&state.skeleton, &ctx);
            let duration = state
                .graph
                .base_clip
                .as_ref()
                .map(|c| c.duration_s.max(0.0))
                .unwrap_or(0.0);
            let rd = out.root_delta;
            let delta_pos = if rd.pos.is_finite() { rd.pos * blend_weight } else { glam::Vec3::ZERO };
            let delta_rot = if rd.rot.is_finite() && rd.rot.length_squared() > 1e-12 {
                nocturne_anim::slerp_identity(rd.rot.normalize(), blend_weight)
            } else {
                glam::Quat::IDENTITY
            };
            let yaw_delta = quat_yaw(delta_rot);
            let notifies: Vec<String> = out
                .notifies
                .iter()
                .map(|event| anim_notify_name(&event.kind).to_string())
                .collect();

            if let Some(player) = world.anim_player_mut(id) {
                if !paused {
                    player.time = advance_clip_time(player.time, effective_dt, duration, looping);
                }
                player.last_root_delta = delta_pos;
                player.last_yaw_delta = yaw_delta;
                player.active_notifies = notifies;
            }
            if root_motion && blend_weight > 0.0 {
                if let Some(transform) = world.get_mut::<nocturne_world::Transform>(id) {
                    let local_delta = transform.rot * delta_pos;
                    let next_pos = transform.pos + local_delta;
                    let next_rot = (delta_rot * transform.rot).normalize();
                    if next_pos.is_finite() {
                        transform.pos = next_pos;
                    }
                    if next_rot.is_finite() && next_rot.length_squared() > 1e-12 {
                        transform.rot = next_rot;
                    }
                }
            }
            stepped += 1;
        }
        stepped
    }
}

/// ECS system facade: advance every [`AnimPlayer`] in `world` through `bridge`.
pub fn step_world_anim_players(
    world: &mut nocturne_world::World,
    bridge: &mut AnimWorldBridge,
    dt: f32,
) -> usize {
    bridge.step_world(world, dt)
}

fn advance_clip_time(current: f32, dt: f32, duration: f32, looping: bool) -> f32 {
    let current = if current.is_finite() { current.max(0.0) } else { 0.0 };
    let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
    if duration <= 1e-5 {
        return 0.0;
    }
    let next = current + dt;
    if looping {
        let x = next % duration;
        if x < 0.0 { x + duration } else { x }
    } else {
        next.min(duration)
    }
}

fn quat_yaw(q: glam::Quat) -> f32 {
    let f = q * glam::Vec3::NEG_Z;
    if f.x.hypot(f.z) > 1e-6 {
        (-f.x).atan2(-f.z)
    } else {
        0.0
    }
}

fn anim_notify_name(kind: &AnimNotifyKind) -> &'static str {
    match kind {
        AnimNotifyKind::HitboxActive { .. } => "HitboxActive",
        AnimNotifyKind::IFrameWindow { .. } => "IFrameWindow",
        AnimNotifyKind::ParryWindow { .. } => "ParryWindow",
        AnimNotifyKind::ComboCancelWindow { .. } => "ComboCancelWindow",
        AnimNotifyKind::FootPlant { .. } => "FootPlant",
        AnimNotifyKind::BladeTrail { .. } => "BladeTrail",
        AnimNotifyKind::AudioCue { .. } => "AudioCue",
        AnimNotifyKind::CameraShake { .. } => "CameraShake",
        AnimNotifyKind::HitStop { .. } => "HitStop",
        AnimNotifyKind::DustBurst { .. } => "DustBurst",
    }
}
