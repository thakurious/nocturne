//! Composable layered animation graph (`AnimGraph`): base locomotion (clip,
//! 2D blend space, or external Motion Matching pose), masked upper-body
//! override layers, additive pose layers, quintic inertialized transitions
//! and always-run post-graph hooks (pose warping, full-body IK, two-handed
//! weapon IK and motion warping).

use std::collections::BTreeMap;

use nocturne_core::{Transform, Vec3};
use nocturne_rig::Skeleton;

use crate::blend::{BlendSpace2D, Inertializer};
use crate::clip::Clip;
use crate::ik::{
    apply_clavicle_and_twist_postpass, apply_two_handed_weapon_ik, GREATSWORD_HILT_SECONDARY_LOCAL,
};
use crate::pose::{
    slerp_identity, AnimNotifyEvent, BoneMask, Pose, POSE_FLAG_FULL_BODY_IK, POSE_FLAG_MOTION_WARPED,
    POSE_FLAG_POSE_WARPED, POSE_FLAG_TWO_HANDED_SOLVED,
};
use crate::warping::{
    MotionWarpReport, MotionWarper, MotionWarpTarget, OrientationWarper, SlopeWarper, StrideWarper,
};

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn step_weight(current: f32, target: f32, dt: f32, fade_in_s: f32, fade_out_s: f32) -> f32 {
    let target = finite_or(target, 0.0).clamp(0.0, 1.0);
    let current = finite_or(current, 0.0).clamp(0.0, 1.0);
    if target > current {
        let fade = finite_or(fade_in_s, 0.15).max(0.0);
        if fade <= 1e-4 {
            return target;
        }
        (current + dt.max(0.0) / fade).min(target)
    } else if target < current {
        let fade = finite_or(fade_out_s, 0.15).max(0.0);
        if fade <= 1e-4 {
            return target;
        }
        (current - dt.max(0.0) / fade).max(target)
    } else {
        target
    }
}

/// Masked additive application; preserves base root motion and only modifies
/// the joints selected by `mask` (if any).
fn apply_additive_masked(base: &Pose, delta: &Pose, mask: Option<&BoneMask>, weight: f32) -> Pose {
    let w_all = finite_or(weight, 0.0).clamp(0.0, 1.0);
    let Some(mask) = mask else {
        let mut out = Pose::apply_additive(base, delta, w_all);
        out.root_delta = base.root_delta;
        return out;
    };
    let n = base.locals.len();
    let mut locals = Vec::with_capacity(n);
    for i in 0..n {
        let b = base.locals[i];
        if let Some(d) = delta.locals.get(i) {
            let w = (mask.weight(i) * w_all).clamp(0.0, 1.0);
            if w <= 1e-6 {
                locals.push(b);
                continue;
            }
            let rot = if d.rot.length_squared() < 1e-12 {
                b.rot
            } else {
                (b.rot * slerp_identity(d.rot.normalize(), w)).normalize()
            };
            let pos = b.pos + d.pos * w;
            let scale = Vec3::new(
                b.scale.x * (1.0 + (d.scale.x - 1.0) * w),
                b.scale.y * (1.0 + (d.scale.y - 1.0) * w),
                b.scale.z * (1.0 + (d.scale.z - 1.0) * w),
            );
            locals.push(Transform { pos, rot: if rot.is_finite() { rot } else { b.rot }, scale });
        } else {
            locals.push(b);
        }
    }
    Pose { locals, root_delta: base.root_delta, flags: base.flags | delta.flags }
}

// ---------------------------------------------------------------------------
// Layer definitions
// ---------------------------------------------------------------------------

/// Upper-body / masked override layer with smooth fade-in/fade-out weights.
#[derive(Clone, Debug)]
pub struct AnimLayer {
    pub name: String,
    pub clip: Clip,
    pub mask: BoneMask,
    pub target_weight: f32,
    pub weight: f32,
    pub fade_in_s: f32,
    pub fade_out_s: f32,
    pub time_s: f32,
    pub prev_time_s: f32,
    pub started: bool,
}

impl AnimLayer {
    pub fn new(name: impl Into<String>, clip: Clip, mask: BoneMask) -> Self {
        Self {
            name: name.into(),
            clip,
            mask,
            target_weight: 1.0,
            weight: 0.0,
            fade_in_s: 0.15,
            fade_out_s: 0.15,
            time_s: 0.0,
            prev_time_s: 0.0,
            started: false,
        }
    }

    pub fn from_clip(clip: Clip, mask: BoneMask) -> Self {
        let name = clip.name.clone();
        Self::new(name, clip, mask)
    }

    pub fn with_target_weight(mut self, weight: f32) -> Self {
        self.target_weight = finite_or(weight, 0.0).clamp(0.0, 1.0);
        self
    }

    /// Builder shorthand: set target weight (layer fades in from zero).
    pub fn with_weight(self, weight: f32) -> Self {
        self.with_target_weight(weight)
    }

    pub fn with_weight_immediate(mut self, weight: f32) -> Self {
        let w = finite_or(weight, 0.0).clamp(0.0, 1.0);
        self.target_weight = w;
        self.weight = w;
        self
    }

    pub fn with_blend(mut self, fade_in_s: f32, fade_out_s: f32) -> Self {
        self.fade_in_s = finite_or(fade_in_s, 0.15).max(0.0);
        self.fade_out_s = finite_or(fade_out_s, 0.15).max(0.0);
        self
    }

    pub fn set_target_weight(&mut self, weight: f32) {
        self.target_weight = finite_or(weight, 0.0).clamp(0.0, 1.0);
    }

    pub fn set_weight_immediate(&mut self, weight: f32) {
        let w = finite_or(weight, 0.0).clamp(0.0, 1.0);
        self.target_weight = w;
        self.weight = w;
    }
}

/// Additive pose layer (hit flinch, breathing, guard brace, stagger lean).
/// Its `delta` is an exact [`Pose::difference_from_ref`] delta relative to a
/// reference/bind pose and composes with zero drift.
#[derive(Clone, Debug)]
pub struct AdditiveLayer {
    pub name: String,
    pub delta: Pose,
    pub mask: Option<BoneMask>,
    pub target_weight: f32,
    pub weight: f32,
    pub fade_in_s: f32,
    pub fade_out_s: f32,
}

impl AdditiveLayer {
    pub fn from_delta(name: impl Into<String>, delta: Pose, weight: f32) -> Self {
        let w = finite_or(weight, 0.0).clamp(0.0, 1.0);
        Self {
            name: name.into(),
            delta,
            mask: None,
            target_weight: w,
            weight: 0.0,
            fade_in_s: 0.15,
            fade_out_s: 0.15,
        }
    }

    /// Build a delta pose from a reference pose and a target pose using
    /// [`Pose::difference_from_ref`].
    pub fn from_poses(
        name: impl Into<String>,
        reference: &Pose,
        pose: &Pose,
        weight: f32,
    ) -> Self {
        let delta = Pose::difference_from_ref(reference, pose);
        Self::from_delta(name, delta, weight)
    }

    pub fn from_pose_reference(
        name: impl Into<String>,
        reference: &Pose,
        pose: &Pose,
        weight: f32,
    ) -> Self {
        Self::from_poses(name, reference, pose, weight)
    }

    pub fn with_mask(mut self, mask: BoneMask) -> Self {
        self.mask = Some(mask);
        self
    }

    pub fn with_target_weight(mut self, weight: f32) -> Self {
        self.target_weight = finite_or(weight, 0.0).clamp(0.0, 1.0);
        self
    }

    pub fn with_weight(self, weight: f32) -> Self {
        self.with_target_weight(weight)
    }

    pub fn with_weight_immediate(mut self, weight: f32) -> Self {
        let w = finite_or(weight, 0.0).clamp(0.0, 1.0);
        self.target_weight = w;
        self.weight = w;
        self
    }

    pub fn with_blend(mut self, fade_in_s: f32, fade_out_s: f32) -> Self {
        self.fade_in_s = finite_or(fade_in_s, 0.15).max(0.0);
        self.fade_out_s = finite_or(fade_out_s, 0.15).max(0.0);
        self
    }

    pub fn set_target_weight(&mut self, weight: f32) {
        self.target_weight = finite_or(weight, 0.0).clamp(0.0, 1.0);
    }
}

/// Post-graph hooks. Enabled hooks always run in a fixed order: pose warping
/// -> full-body IK -> two-handed weapon IK -> motion warping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostGraphHooks {
    pub pose_warping: bool,
    pub motion_warping: bool,
    pub full_body_ik: bool,
    pub two_handed_weapon_ik: bool,
}

impl Default for PostGraphHooks {
    fn default() -> Self {
        Self {
            pose_warping: true,
            motion_warping: true,
            full_body_ik: true,
            two_handed_weapon_ik: true,
        }
    }
}

/// Inputs for [`StrideWarper`] through the graph post hook.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrideWarpInput {
    pub actual_speed: f32,
    pub clip_speed: f32,
}

/// Inputs for [`OrientationWarper`] through the graph post hook.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrientationWarpInput {
    pub movement_dir_local: Vec3,
    pub target_facing_local: Vec3,
}

/// Inputs for [`SlopeWarper`] through the graph post hook.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlopeWarpInput {
    pub terrain_normal_local: Vec3,
}

/// Per-frame context passed into [`AnimGraph::evaluate`].
#[derive(Clone, Debug, Default)]
pub struct AnimGraphContext {
    pub dt: f32,
    pub blend_space_coords: Option<[f32; 2]>,
    pub blend_phase_01: f32,
    pub blend_prev_phase_01: f32,
    /// Pre-evaluated Motion Matching (or external) locomotion pose.
    pub external_locomotion: Option<Pose>,
    pub external_root_delta: Option<Transform>,
    pub external_notifies: Vec<AnimNotifyEvent>,
    pub layer_weights: BTreeMap<String, f32>,
    pub additive_weights: BTreeMap<String, f32>,
    pub stride_input: Option<StrideWarpInput>,
    pub orientation_input: Option<OrientationWarpInput>,
    pub slope_input: Option<SlopeWarpInput>,
    pub two_handed_grip: Option<bool>,
    pub motion_warp_target: Option<MotionWarpTarget>,
    pub root_world: Option<Transform>,
}

impl AnimGraphContext {
    pub fn new(dt: f32) -> Self {
        Self { dt: finite_or(dt, 1.0 / 60.0), ..Default::default() }
    }

    pub fn with_external_pose(
        mut self,
        pose: Pose,
        root_delta: Transform,
        notifies: Vec<AnimNotifyEvent>,
    ) -> Self {
        self.external_locomotion = Some(pose);
        self.external_root_delta = Some(root_delta);
        self.external_notifies = notifies;
        self
    }

    pub fn with_blend_coords(mut self, coords: [f32; 2], phase_01: f32, prev_phase_01: f32) -> Self {
        self.blend_space_coords = Some(coords);
        self.blend_phase_01 = finite_or(phase_01, 0.0).clamp(0.0, 1.0);
        self.blend_prev_phase_01 = finite_or(prev_phase_01, 0.0).clamp(0.0, 1.0);
        self
    }

    pub fn with_layer_weight(mut self, name: impl Into<String>, target: f32) -> Self {
        self.layer_weights.insert(name.into(), finite_or(target, 0.0).clamp(0.0, 1.0));
        self
    }

    pub fn with_additive_weight(mut self, name: impl Into<String>, target: f32) -> Self {
        self.additive_weights.insert(name.into(), finite_or(target, 0.0).clamp(0.0, 1.0));
        self
    }

    pub fn with_stride_input(mut self, actual_speed: f32, clip_speed: f32) -> Self {
        self.stride_input = Some(StrideWarpInput { actual_speed, clip_speed });
        self
    }

    pub fn with_orientation_input(mut self, movement_dir_local: Vec3, target_facing_local: Vec3) -> Self {
        self.orientation_input = Some(OrientationWarpInput { movement_dir_local, target_facing_local });
        self
    }

    pub fn with_slope_input(mut self, terrain_normal_local: Vec3) -> Self {
        self.slope_input = Some(SlopeWarpInput { terrain_normal_local });
        self
    }

    pub fn with_two_handed_grip(mut self, on: bool) -> Self {
        self.two_handed_grip = Some(on);
        self
    }

    pub fn with_motion_warp(mut self, target: MotionWarpTarget, root_world: Transform) -> Self {
        self.motion_warp_target = Some(target);
        self.root_world = Some(root_world);
        self
    }
}

/// Output of one [`AnimGraph::evaluate`] frame.
#[derive(Clone, Debug)]
pub struct AnimGraphOutput {
    pub pose: Pose,
    pub root_delta: Transform,
    pub notifies: Vec<AnimNotifyEvent>,
    pub base_finished: bool,
    pub root_world: Option<Transform>,
    pub motion_warp: Option<MotionWarpReport>,
    pub applied_hooks: PostGraphHooks,
}

/// Composable layered animation graph.
#[derive(Clone)]
pub struct AnimGraph {
    pub inertializer: Inertializer,
    pub hooks: PostGraphHooks,
    pub default_blend_s: f32,
    pub base_clip: Option<Clip>,
    base_time_s: f32,
    base_prev_time_s: f32,
    base_started: bool,
    base_finished: bool,
    pub blend_space: Option<BlendSpace2D>,
    pub override_layers: Vec<AnimLayer>,
    pub additive_layers: Vec<AdditiveLayer>,
    pub stride_warper: StrideWarper,
    pub orientation_warper: OrientationWarper,
    pub slope_warper: SlopeWarper,
    pub motion_warper: MotionWarper,
    pub full_body_ik_hook: Option<fn(&Skeleton, &mut Pose, &AnimGraphContext)>,
    last_base_pose: Pose,
    prev_base_pose: Pose,
}

impl AnimGraph {
    pub fn new(skeleton: &Skeleton) -> Self {
        let bind = Pose::bind_pose(skeleton);
        Self {
            inertializer: Inertializer::new(skeleton),
            hooks: PostGraphHooks::default(),
            default_blend_s: 0.18,
            base_clip: None,
            base_time_s: 0.0,
            base_prev_time_s: 0.0,
            base_started: false,
            base_finished: false,
            blend_space: None,
            override_layers: Vec::new(),
            additive_layers: Vec::new(),
            stride_warper: StrideWarper::default(),
            orientation_warper: OrientationWarper::default(),
            slope_warper: SlopeWarper::default(),
            motion_warper: MotionWarper::default(),
            full_body_ik_hook: None,
            last_base_pose: bind.clone(),
            prev_base_pose: bind,
        }
    }

    pub fn with_base_clip(mut self, clip: Clip) -> Self {
        self.base_clip = Some(clip);
        self.blend_space = None;
        self.base_time_s = 0.0;
        self.base_prev_time_s = 0.0;
        self.base_started = false;
        self.base_finished = false;
        self
    }

    pub fn with_blend_space(mut self, space: BlendSpace2D) -> Self {
        self.blend_space = Some(space);
        self.base_clip = None;
        self.base_started = false;
        self
    }

    pub fn with_override_layer(mut self, layer: AnimLayer) -> Self {
        self.override_layers.push(layer);
        self
    }

    pub fn with_additive_layer(mut self, layer: AdditiveLayer) -> Self {
        self.additive_layers.push(layer);
        self
    }

    pub fn with_blend_duration(mut self, blend_s: f32) -> Self {
        self.default_blend_s = finite_or(blend_s, 0.18).clamp(0.0, 1.0);
        self
    }

    pub fn with_hooks(mut self, hooks: PostGraphHooks) -> Self {
        self.hooks = hooks;
        self
    }

    pub fn with_pose_warping(mut self, on: bool) -> Self {
        self.hooks.pose_warping = on;
        self
    }

    pub fn with_motion_warping(mut self, on: bool) -> Self {
        self.hooks.motion_warping = on;
        self
    }

    pub fn with_full_body_ik(mut self, on: bool) -> Self {
        self.hooks.full_body_ik = on;
        self
    }

    pub fn with_two_handed_weapon_ik(mut self, on: bool) -> Self {
        self.hooks.two_handed_weapon_ik = on;
        self
    }

    pub fn with_stride_warper(mut self, warper: StrideWarper) -> Self {
        self.stride_warper = warper;
        self
    }

    pub fn with_orientation_warper(mut self, warper: OrientationWarper) -> Self {
        self.orientation_warper = warper;
        self
    }

    pub fn with_slope_warper(mut self, warper: SlopeWarper) -> Self {
        self.slope_warper = warper;
        self
    }

    pub fn with_motion_warper(mut self, warper: MotionWarper) -> Self {
        self.motion_warper = warper;
        self
    }

    pub fn with_full_body_ik_hook(
        mut self,
        hook: fn(&Skeleton, &mut Pose, &AnimGraphContext),
    ) -> Self {
        self.full_body_ik_hook = Some(hook);
        self
    }

    /// Switch the base clip with a velocity-continuous quintic inertialized
    /// transition.
    pub fn transition_base_clip(
        &mut self,
        skeleton: &Skeleton,
        clip: Clip,
        dt: f32,
        blend_s: f32,
    ) {
        let new_pose = clip.sample_pose(skeleton, 0.0);
        let dt = finite_or(dt, 1.0 / 60.0).clamp(1e-4, 0.1);
        let blend_s = finite_or(blend_s, self.default_blend_s).clamp(0.0, 1.0);
        if blend_s > 1e-4 {
            self.inertializer.trigger_transition(
                &self.last_base_pose,
                &self.prev_base_pose,
                &new_pose,
                dt,
                blend_s,
            );
        } else {
            self.inertializer.reset();
        }
        self.base_clip = Some(clip);
        self.blend_space = None;
        self.base_time_s = 0.0;
        self.base_prev_time_s = 0.0;
        self.base_started = false;
        self.base_finished = false;
    }

    pub fn set_base_clip(&mut self, skeleton: &Skeleton, clip: Clip, dt: f32, blend_s: f32) {
        self.transition_base_clip(skeleton, clip, dt, blend_s);
    }

    pub fn set_blend_space(&mut self, space: BlendSpace2D) {
        self.blend_space = Some(space);
        self.base_clip = None;
        self.base_started = false;
        self.base_finished = false;
        self.inertializer.reset();
    }

    pub fn add_override_layer(&mut self, layer: AnimLayer) -> usize {
        let idx = self.override_layers.len();
        self.override_layers.push(layer);
        idx
    }

    pub fn add_additive_layer(&mut self, layer: AdditiveLayer) -> usize {
        let idx = self.additive_layers.len();
        self.additive_layers.push(layer);
        idx
    }

    pub fn set_layer_target_weight(&mut self, name: &str, target: f32) -> bool {
        if let Some(layer) = self.override_layers.iter_mut().find(|l| l.name == name) {
            layer.set_target_weight(target);
            true
        } else {
            false
        }
    }

    pub fn set_additive_target_weight(&mut self, name: &str, target: f32) -> bool {
        if let Some(layer) = self.additive_layers.iter_mut().find(|l| l.name == name) {
            layer.set_target_weight(target);
            true
        } else {
            false
        }
    }

    pub fn reset(&mut self, skeleton: &Skeleton) {
        self.inertializer.reset();
        self.stride_warper.reset();
        self.orientation_warper.reset();
        self.slope_warper.reset();
        self.motion_warper.reset();
        for layer in &mut self.override_layers {
            layer.started = false;
            layer.time_s = 0.0;
            layer.prev_time_s = 0.0;
        }
        self.base_started = false;
        self.base_time_s = 0.0;
        self.base_prev_time_s = 0.0;
        self.base_finished = false;
        let bind = Pose::bind_pose(skeleton);
        self.last_base_pose = bind.clone();
        self.prev_base_pose = bind;
    }

    /// Evaluate one frame of the layered graph.
    pub fn evaluate(&mut self, skeleton: &Skeleton, ctx: &AnimGraphContext) -> AnimGraphOutput {
        let dt = finite_or(ctx.dt, 1.0 / 60.0).clamp(0.0, 0.1);
        let mut notifies: Vec<AnimNotifyEvent> = Vec::new();
        let mut finished = false;
        let mut active_two_handed = false;
        let mut frame_prev_t = 0.0f32;
        let mut frame_t = 0.0f32;
        let mut base_pose: Pose;

        if let Some(ext) = &ctx.external_locomotion {
            base_pose = ext.clone();
            if let Some(rd) = &ctx.external_root_delta {
                base_pose.root_delta = *rd;
            }
            notifies.extend(ctx.external_notifies.iter().cloned());
            self.inertializer.reset();
            self.prev_base_pose = self.last_base_pose.clone();
            self.last_base_pose = base_pose.clone();
        } else if self.base_clip.is_some() {
            if !self.base_started {
                self.base_started = true;
                self.base_time_s = 0.0;
                self.base_prev_time_s = 0.0;
                frame_t = 0.0;
                frame_prev_t = -1.0;
            } else {
                let (dur, looping) = {
                    let clip = self.base_clip.as_ref().expect("base clip");
                    (clip.duration_s.max(1e-4), clip.looping)
                };
                let prev_t = self.base_time_s;
                let new_t = if looping {
                    let mut x = (prev_t + dt) % dur;
                    if x < 0.0 {
                        x += dur;
                    }
                    x
                } else {
                    let nt = (prev_t + dt).min(dur);
                    if prev_t >= dur - 1e-7 || nt >= dur - 1e-7 {
                        finished = true;
                    }
                    nt
                };
                frame_prev_t = prev_t;
                frame_t = new_t;
                self.base_prev_time_s = prev_t;
                self.base_time_s = new_t;
                self.base_finished = finished;
            }
            let clip = self.base_clip.as_ref().expect("base clip");
            let ev_clip_two_handed = clip.two_handed_grip;
            let (mut pose, evs) = clip.sample(skeleton, frame_t, frame_prev_t);
            active_two_handed |= ev_clip_two_handed;
            if !evs.is_empty() {
                notifies.extend(evs);
            }
            if self.inertializer.is_active() {
                self.inertializer.apply(&mut pose, dt.max(1e-4));
            }
            base_pose = pose;
            self.prev_base_pose = self.last_base_pose.clone();
            self.last_base_pose = base_pose.clone();
        } else if self.blend_space.is_some() {
            let [x, z] = ctx.blend_space_coords.unwrap_or([0.0, 0.0]);
            let phase = finite_or(ctx.blend_phase_01, 0.0).clamp(0.0, 1.0);
            let prev_phase = finite_or(ctx.blend_prev_phase_01, phase).clamp(0.0, 1.0);
            let space = self.blend_space.as_ref().expect("blend space");
            let (pose, evs) = space.sample(skeleton, x, z, phase, prev_phase);
            notifies.extend(evs);
            base_pose = pose;
            self.prev_base_pose = self.last_base_pose.clone();
            self.last_base_pose = base_pose.clone();
        } else {
            base_pose = Pose::bind_pose(skeleton);
            self.prev_base_pose = self.last_base_pose.clone();
            self.last_base_pose = base_pose.clone();
        }

        // Masked override layers (upper body / custom bone masks). Root motion
        // always comes from the base locomotion layer.
        for layer in &mut self.override_layers {
            if let Some(w) = ctx.layer_weights.get(&layer.name) {
                layer.target_weight = finite_or(*w, 0.0).clamp(0.0, 1.0);
            }
            layer.weight = step_weight(
                layer.weight,
                layer.target_weight,
                dt,
                layer.fade_in_s,
                layer.fade_out_s,
            );
            if layer.weight <= 1e-5 && layer.target_weight <= 1e-5 {
                continue;
            }
            let (t, prev_t) = if !layer.started {
                layer.started = true;
                layer.time_s = 0.0;
                layer.prev_time_s = 0.0;
                (0.0, -1.0)
            } else {
                let dur = layer.clip.duration_s.max(1e-4);
                let prev = layer.time_s;
                let nt = if layer.clip.looping {
                    let mut x = (prev + dt) % dur;
                    if x < 0.0 {
                        x += dur;
                    }
                    x
                } else {
                    (prev + dt).min(dur)
                };
                layer.prev_time_s = prev;
                layer.time_s = nt;
                (nt, prev)
            };
            let (layer_pose, evs) = layer.clip.sample(skeleton, t, prev_t);
            let clip_two_handed = layer.clip.two_handed_grip;
            if layer.weight > 0.5 && !evs.is_empty() {
                notifies.extend(evs);
            }
            if clip_two_handed && layer.weight > 0.5 {
                active_two_handed = true;
            }
            if layer.weight > 1e-5 {
                let base_root = base_pose.root_delta;
                let mut blended = Pose::blend_masked(&base_pose, &layer_pose, &layer.mask, layer.weight);
                blended.root_delta = base_root;
                base_pose = blended;
            }
        }

        // Additive pose layers (hit flinch, breathing, guard brace, lean).
        for layer in &mut self.additive_layers {
            if let Some(w) = ctx.additive_weights.get(&layer.name) {
                layer.target_weight = finite_or(*w, 0.0).clamp(0.0, 1.0);
            }
            layer.weight = step_weight(
                layer.weight,
                layer.target_weight,
                dt,
                layer.fade_in_s,
                layer.fade_out_s,
            );
            if layer.weight <= 1e-5 {
                continue;
            }
            base_pose = apply_additive_masked(&base_pose, &layer.delta, layer.mask.as_ref(), layer.weight);
        }

        // Post-graph hooks: never bypassed when enabled.
        if self.hooks.pose_warping {
            let mut any = false;
            if let Some(input) = &ctx.stride_input {
                self.stride_warper.apply(
                    &mut base_pose,
                    skeleton,
                    input.actual_speed,
                    input.clip_speed,
                    dt,
                );
                any = true;
            }
            if let Some(input) = &ctx.orientation_input {
                self.orientation_warper.apply(
                    &mut base_pose,
                    skeleton,
                    input.movement_dir_local,
                    input.target_facing_local,
                    dt,
                );
                any = true;
            }
            if let Some(input) = &ctx.slope_input {
                self.slope_warper.apply(&mut base_pose, skeleton, input.terrain_normal_local, dt);
                any = true;
            }
            if any {
                base_pose.flags |= POSE_FLAG_POSE_WARPED;
            }
        }
        if self.hooks.full_body_ik {
            if let Some(hook) = self.full_body_ik_hook {
                hook(skeleton, &mut base_pose, ctx);
            } else {
                apply_clavicle_and_twist_postpass(&mut base_pose, skeleton);
            }
            base_pose.flags |= POSE_FLAG_FULL_BODY_IK;
        }
        if self.hooks.two_handed_weapon_ik {
            let grip = ctx.two_handed_grip.unwrap_or(active_two_handed);
            if grip {
                let _ = apply_two_handed_weapon_ik(
                    &mut base_pose,
                    skeleton,
                    "hand_r_grip",
                    GREATSWORD_HILT_SECONDARY_LOCAL,
                );
                base_pose.flags |= POSE_FLAG_TWO_HANDED_SOLVED;
            }
        }
        let mut root_world_out: Option<Transform> = None;
        let mut motion_warp: Option<MotionWarpReport> = None;
        if self.hooks.motion_warping {
            if let Some(target) = ctx.motion_warp_target.as_ref() {
                if let Some(mut rw) = ctx.root_world {
                    if ctx.external_locomotion.is_none() {
                        if let Some(clip) = self.base_clip.as_ref() {
                            let report = self.motion_warper.apply(
                                clip,
                                frame_prev_t.max(0.0),
                                frame_t,
                                &mut rw,
                                Some(target),
                            );
                            if report.applied {
                                base_pose.root_delta = report.warped_delta;
                                base_pose.flags |= POSE_FLAG_MOTION_WARPED;
                            }
                            root_world_out = Some(rw);
                            motion_warp = Some(report);
                        }
                    }
                }
            }
        }

        let root_delta = base_pose.root_delta;
        AnimGraphOutput {
            pose: base_pose,
            root_delta,
            notifies,
            base_finished: finished,
            root_world: root_world_out,
            motion_warp,
            applied_hooks: self.hooks,
        }
    }
}
