"""W8-2A: Headless Blender 5.3 pipeline for:
  1. Real CC0 human motion-capture retargeting (Quaternius UAL 53-bone Rigify ->
     58-bone Ashen Vanguard rigged hero) using exact world-space delta rotation +
     T-pose-to-A-pose rest-direction alignment + scaled root/pelvis translation.
  2. Organic, full-body 30 fps dragon animation authoring for the 74-bone
     Abyssal Wyvern (6 rich biomechanical combat & locomotion clips with real
     anticipation, weight shift, quadruped gait, wing downstroke lag, S-wave
     spine/neck/tail propagation, and parabolic leap).

Usage:
    nice -n 10 blender --background --factory-startup --python tools/character_forge/retarget_ual_mocap.py
"""
from __future__ import annotations

import math
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

import bpy
from mathutils import Euler, Matrix, Quaternion, Vector

UAL_GLTF = Path("/data/nocturne-scratch/mocap/quaternius-ual/glTF/AnimationLibrary_Godot_Standard.gltf")
WARRIOR_RIGGED = Path("/data/nocturne-scratch/w7-models/rigged/ashen_vanguard_rigged.glb")
WARRIOR_MOCAP_OUT = Path("/data/nocturne-scratch/w7-models/rigged/ashen_vanguard_mocap.glb")
WYVERN_RIGGED = Path("/data/nocturne-scratch/w7-models/rigged/abyssal_wyvern_rigged.glb")
WYVERN_MOCAP_OUT = Path("/data/nocturne-scratch/w7-models/rigged/abyssal_wyvern_mocap.glb")

TARGET_FPS = 30

# Essential combat & locomotion clips from Quaternius UAL (46 total available).
WARRIOR_CLIPS: List[str] = [
    "Sword_Idle",
    "Walk_Loop",
    "Jog_Fwd_Loop",
    "Sprint_Loop",
    "Sword_Attack_RM",
    "Sword_Attack",
    "Roll_RM",
    "Roll",
    "Jump_Start",
    "Jump_Loop",
    "Jump_Land",
    "Hit_Chest",
    "Hit_Head",
    "Punch_Cross",
    "Spell_Simple_Shoot",
    "Idle_Loop",
    "Death01",
]

# Ordered top-down (parent before child) mapping: (dst_warrior_bone, src_ual_bone)
BONE_MAP: List[Tuple[str, str]] = [
    ("pelvis", "DEF-hips"),
    ("spine", "DEF-spine.002"),
    ("chest", "DEF-spine.003"),
    ("neck", "DEF-neck"),
    ("head", "DEF-head"),
    # Left arm + fingers
    ("clavicle_l", "DEF-shoulder.L"),
    ("upperarm_l", "DEF-upper_arm.L"),
    ("forearm_l", "DEF-forearm.L"),
    ("hand_l", "DEF-hand.L"),
    ("thumb_01_l", "DEF-thumb.01.L"),
    ("thumb_02_l", "DEF-thumb.02.L"),
    ("index_01_l", "DEF-f_index.01.L"),
    ("index_02_l", "DEF-f_index.02.L"),
    ("middle_01_l", "DEF-f_middle.01.L"),
    ("middle_02_l", "DEF-f_middle.02.L"),
    ("ring_01_l", "DEF-f_ring.01.L"),
    ("ring_02_l", "DEF-f_ring.02.L"),
    ("pinky_01_l", "DEF-f_pinky.01.L"),
    ("pinky_02_l", "DEF-f_pinky.02.L"),
    # Right arm + fingers
    ("clavicle_r", "DEF-shoulder.R"),
    ("upperarm_r", "DEF-upper_arm.R"),
    ("forearm_r", "DEF-forearm.R"),
    ("hand_r", "DEF-hand.R"),
    ("thumb_01_r", "DEF-thumb.01.R"),
    ("thumb_02_r", "DEF-thumb.02.R"),
    ("index_01_r", "DEF-f_index.01.R"),
    ("index_02_r", "DEF-f_index.02.R"),
    ("middle_01_r", "DEF-f_middle.01.R"),
    ("middle_02_r", "DEF-f_middle.02.R"),
    ("ring_01_r", "DEF-f_ring.01.R"),
    ("ring_02_r", "DEF-f_ring.02.R"),
    ("pinky_01_r", "DEF-f_pinky.01.R"),
    ("pinky_02_r", "DEF-f_pinky.02.R"),
    # Left leg
    ("thigh_l", "DEF-thigh.L"),
    ("shin_l", "DEF-shin.L"),
    ("foot_l", "DEF-foot.L"),
    ("toe_l", "DEF-toe.L"),
    # Right leg
    ("thigh_r", "DEF-thigh.R"),
    ("shin_r", "DEF-shin.R"),
    ("foot_r", "DEF-foot.R"),
    ("toe_r", "DEF-toe.R"),
]

# Child bone used to measure true anatomical limb axis for T-pose -> A-pose alignment.
ARM_AXIS_CHILDREN: Dict[str, Tuple[str, str]] = {
    # dst_bone: (src_child_for_axis, dst_child_for_axis)
    "upperarm_l": ("DEF-forearm.L", "forearm_l"),
    "forearm_l": ("DEF-hand.L", "hand_l"),
    "hand_l": ("DEF-f_middle.01.L", "middle_01_l"),
    "upperarm_r": ("DEF-forearm.R", "forearm_r"),
    "forearm_r": ("DEF-hand.R", "hand_r"),
    "hand_r": ("DEF-f_middle.01.R", "middle_01_r"),
}


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.context.scene.render.fps = TARGET_FPS
    bpy.context.scene.render.fps_base = 1.0


def ensure_action_slot_for_obj(action: bpy.types.Action, obj: bpy.types.Object):
    """Blender 5.3 layered Action helper: attach action + ensure compatible OB slot."""
    if obj.animation_data is None:
        obj.animation_data_create()
    obj.animation_data.action = action
    if hasattr(action, "slots"):
        slot = None
        for s in action.slots:
            if s.target_id_type == "OBJECT":
                slot = s
                break
        if slot is None:
            slot = action.slots.new(id_type="OBJECT", name=obj.name)
        obj.animation_data.action_slot = slot


def get_action_fcurve_bag(action: bpy.types.Action, obj: bpy.types.Object):
    """Return the Blender 5.3 channelbag for `obj`'s slot on `action`."""
    ensure_action_slot_for_obj(action, obj)
    slot = obj.animation_data.action_slot
    if len(action.layers) == 0:
        layer = action.layers.new("Layer")
    else:
        layer = action.layers[0]
    if len(layer.strips) == 0:
        strip = layer.strips.new(type="KEYFRAME")
    else:
        strip = layer.strips[0]
    cb = strip.channelbag(slot, ensure=True)
    return cb


def write_fcurve_samples(cb, data_path: str, comps: int, frames: List[int], values: List[Tuple[float, ...]]):
    """Fast direct keyframe population on a Blender 5.3 channelbag (LINEAR interpolation)."""
    n = len(frames)
    for idx in range(comps):
        fc = cb.fcurves.find(data_path, index=idx)
        if fc is None:
            fc = cb.fcurves.new(data_path, index=idx)
        fc.keyframe_points.add(n)
        flat = [0.0] * (n * 2)
        for i in range(n):
            flat[i * 2] = float(frames[i])
            flat[i * 2 + 1] = float(values[i][idx])
        fc.keyframe_points.foreach_set("co", flat)
        for kp in fc.keyframe_points:
            kp.interpolation = "LINEAR"
        fc.update()


def ortho_frame(primary: Vector, hint_fwd: Vector) -> Matrix:
    """Build right-handed orthonormal 3x3 basis with col0=primary, col1~=hint_fwd."""
    x = primary.normalized()
    y = hint_fwd - x * hint_fwd.dot(x)
    if y.length < 1e-6:
        fallback = Vector((0.0, 1.0, 0.0)) if abs(x.y) < 0.9 else Vector((0.0, 0.0, 1.0))
        y = fallback - x * fallback.dot(x)
    y.normalize()
    z = x.cross(y).normalized()
    return Matrix((x, y, z)).transposed()


def swing_twist_decompose(q: Quaternion, axis: Vector) -> Tuple[Quaternion, Quaternion, float]:
    """Decompose unit quaternion q = q_swing @ q_twist around unit `axis`.
    Returns (q_swing, q_twist, twist_angle_rad) with twist_angle in [-pi, pi].
    """
    ax = axis.normalized()
    v = Vector((q.x, q.y, q.z))
    proj = ax * v.dot(ax)
    q_twist = Quaternion((q.w, proj.x, proj.y, proj.z))
    if q_twist.magnitude < 1e-8:
        q_twist = Quaternion((1.0, 0.0, 0.0, 0.0))
    else:
        q_twist.normalize()
    q_swing = (q @ q_twist.conjugated()).normalized()
    # Signed angle around ax in [-pi, pi]
    sin_half = Vector((q_twist.x, q_twist.y, q_twist.z)).dot(ax)
    angle = 2.0 * math.atan2(sin_half, q_twist.w)
    if angle > math.pi:
        angle -= 2.0 * math.pi
    elif angle < -math.pi:
        angle += 2.0 * math.pi
    return q_swing, q_twist, angle


def compute_t_to_a_alignments(
    src_arm: bpy.types.Object,
    dst_arm: bpy.types.Object,
    r_facing: Matrix,
) -> Dict[str, Matrix]:
    """Compute world-space rotation R_t_to_a[dst_bone] taking UAL's T-pose limb axis
    onto Ashen Vanguard's A-pose limb axis (both in Warrior's facing frame).

    Torso, head, clavicle, and legs stand upright in both rigs -> Identity.
    Arms & hands have a ~55-70 deg T-pose -> A-pose rest offset which MUST be
    compensated so retargeted poses match UAL's exact physical world pose!
    Forearm alignment builds incrementally on upperarm alignment to guarantee
    ZERO spurious roll jump across the elbow.
    """
    m_src_w = src_arm.matrix_world
    m_dst_w = dst_arm.matrix_world
    src_map = dict(BONE_MAP)
    align: Dict[str, Matrix] = {}

    for dst_name, _ in BONE_MAP:
        align[dst_name] = Matrix.Identity(3)

    for s_sfx, d_sfx in ((".L", "_l"), (".R", "_r")):
        # Upperarm shortest-arc T->A alignment
        ua_dst = f"upperarm{d_sfx}"
        ua_src = src_map[ua_dst]
        ua_sc, ua_dc = ARM_AXIS_CHILDREN[ua_dst]
        s_h = r_facing @ (m_src_w @ src_arm.data.bones[ua_src].head_local)
        s_t = r_facing @ (m_src_w @ src_arm.data.bones[ua_sc].head_local)
        d_h = m_dst_w @ dst_arm.data.bones[ua_dst].head_local
        d_t = m_dst_w @ dst_arm.data.bones[ua_dc].head_local
        r_upper = (s_t - s_h).normalized().rotation_difference((d_t - d_h).normalized()).to_matrix()
        align[ua_dst] = r_upper

        # Forearm: start from r_upper, then apply only the minimal bend delta -> zero elbow twist jump!
        fa_dst = f"forearm{d_sfx}"
        fa_src = src_map[fa_dst]
        fa_sc, fa_dc = ARM_AXIS_CHILDREN[fa_dst]
        s_h = r_facing @ (m_src_w @ src_arm.data.bones[fa_src].head_local)
        s_t = r_facing @ (m_src_w @ src_arm.data.bones[fa_sc].head_local)
        d_h = m_dst_w @ dst_arm.data.bones[fa_dst].head_local
        d_t = m_dst_w @ dst_arm.data.bones[fa_dc].head_local
        u_mid = (r_upper @ (s_t - s_h)).normalized()
        r_fore_delta = u_mid.rotation_difference((d_t - d_h).normalized()).to_matrix()
        r_fore = r_fore_delta @ r_upper
        align[fa_dst] = r_fore

        # Hand: orthonormal alignment using (middle finger axis, index-to-pinky palm plane).
        dst_hand = f"hand{d_sfx}"
        src_hand = f"DEF-hand{s_sfx}"
        s_h = r_facing @ (m_src_w @ src_arm.data.bones[src_hand].head_local)
        s_mid = r_facing @ (m_src_w @ src_arm.data.bones[f"DEF-f_middle.01{s_sfx}"].head_local)
        s_idx = r_facing @ (m_src_w @ src_arm.data.bones[f"DEF-f_index.01{s_sfx}"].head_local)
        s_pnk = r_facing @ (m_src_w @ src_arm.data.bones[f"DEF-f_pinky.01{s_sfx}"].head_local)

        d_h = m_dst_w @ dst_arm.data.bones[dst_hand].head_local
        d_mid = m_dst_w @ dst_arm.data.bones[f"middle_01{d_sfx}"].head_local
        d_idx = m_dst_w @ dst_arm.data.bones[f"index_01{d_sfx}"].head_local
        d_pnk = m_dst_w @ dst_arm.data.bones[f"pinky_01{d_sfx}"].head_local

        f_src = ortho_frame(s_mid - s_h, s_idx - s_pnk)
        f_dst = ortho_frame(d_mid - d_h, d_idx - d_pnk)
        r_hand = f_dst @ f_src.transposed()
        align[dst_hand] = r_hand

        # Fingers inherit hand alignment.
        for fprefix in ("thumb", "index", "middle", "ring", "pinky"):
            for seg in ("01", "02"):
                fn = f"{fprefix}_{seg}{d_sfx}"
                if fn in align:
                    align[fn] = r_hand.copy()

    return align


def retarget_warrior_mocap():
    print("\n=== Deliverable 1: Retargeting Quaternius UAL -> Ashen Vanguard ===")
    clear_scene()

    # 1. Import Ashen Vanguard first and record its objects.
    bpy.ops.import_scene.gltf(filepath=str(WARRIOR_RIGGED))
    warrior_objs = set(bpy.data.objects)
    dst_arm = next(o for o in warrior_objs if o.type == "ARMATURE")
    dst_arm.name = "ashen_vanguard_skin"

    # 2. Import UAL library (at TARGET_FPS = 30).
    bpy.ops.import_scene.gltf(filepath=str(UAL_GLTF))
    ual_objs = [o for o in bpy.data.objects if o not in warrior_objs]
    src_arm = next(o for o in ual_objs if o.type == "ARMATURE")

    # Verify all required clips exist.
    src_actions: Dict[str, bpy.types.Action] = {}
    for clip_name in WARRIOR_CLIPS:
        act = bpy.data.actions.get(clip_name)
        if act is None:
            raise RuntimeError(f"UAL clip '{clip_name}' not found in {UAL_GLTF}")
        src_actions[clip_name] = act

    # UAL faces -Y in Blender (+Z glTF); Ashen Vanguard faces +Y in Blender (-Z glTF).
    # Rotate UAL world space by 180 deg around Blender Z (+Y glTF up).
    r_facing = Matrix.Rotation(math.pi, 3, "Z")

    m_src_w = src_arm.matrix_world.copy()
    m_src_w3 = m_src_w.to_3x3()
    m_dst_w = dst_arm.matrix_world.copy()
    m_dst_w3 = m_dst_w.to_3x3()
    m_dst_w_inv = m_dst_w.inverted()

    # Precompute rest world rotations and T-to-A rest-pose alignment matrices.
    r_t_to_a = compute_t_to_a_alignments(src_arm, dst_arm, r_facing)

    src_rest_w3: Dict[str, Matrix] = {}
    dst_rest_w3: Dict[str, Matrix] = {}
    for dst_name, src_name in BONE_MAP:
        sb = src_arm.data.bones[src_name]
        db = dst_arm.data.bones[dst_name]
        src_rest_w3[src_name] = r_facing @ (m_src_w3 @ sb.matrix_local.to_3x3())
        dst_rest_w3[dst_name] = m_dst_w3 @ db.matrix_local.to_3x3()

    # Also record rest world rotations for ALL dst bones (for parent lookups).
    all_dst_rest_w3: Dict[str, Matrix] = {
        b.name: (m_dst_w3 @ b.matrix_local.to_3x3()) for b in dst_arm.data.bones
    }

    # Pelvis height ratio for exact root translation scaling (preserves ground contact).
    src_hips_rest_w = r_facing @ (m_src_w @ src_arm.data.bones["DEF-hips"].head_local)
    dst_pelvis_rest_w = m_dst_w @ dst_arm.data.bones["pelvis"].head_local
    pelvis_scale = dst_pelvis_rest_w.z / max(src_hips_rest_w.z, 1e-4)
    dst_pelvis_rest_local_inv = dst_arm.data.bones["pelvis"].matrix_local.inverted()
    print(
        f"  Pelvis height scaling: src={src_hips_rest_w.z:.4f}m -> dst={dst_pelvis_rest_w.z:.4f}m "
        f"(ratio={pelvis_scale:.4f})"
    )

    # Set all dst pose bones to QUATERNION mode.
    for pb in dst_arm.pose.bones:
        pb.rotation_mode = "QUATERNION"

    # Retarget each clip cleanly into a dedicated new Action on `dst_arm`.
    retargeted_actions: List[bpy.types.Action] = []
    dst_bone_order = [d for d, _ in BONE_MAP]
    dst_to_src = dict(BONE_MAP)
    dst_parent_map = {
        b.name: (b.parent.name if b.parent else None) for b in dst_arm.data.bones
    }

    # Twist helper bones populated via swing-twist distribution so large arm/leg
    # rotations never candy-wrapper at a single joint!
    twist_bones = [
        "upperarm_twist_l", "forearm_twist_l",
        "upperarm_twist_r", "forearm_twist_r",
        "thigh_twist_l", "thigh_twist_r",
    ]
    all_output_bones = dst_bone_order + twist_bones

    # Anatomical local bone axes (in each bone's own rest local space) for swing-twist decomposition.
    local_axes: Dict[str, Vector] = {}
    for bname, cname in [
        ("upperarm_l", "forearm_l"), ("forearm_l", "hand_l"),
        ("upperarm_r", "forearm_r"), ("forearm_r", "hand_r"),
        ("thigh_l", "shin_l"), ("thigh_r", "shin_r"),
    ]:
        bh = m_dst_w @ dst_arm.data.bones[bname].head_local
        ch = m_dst_w @ dst_arm.data.bones[cname].head_local
        ax_w = (ch - bh).normalized()
        local_axes[bname] = (all_dst_rest_w3[bname].transposed() @ ax_w).normalized()

    # Ensure source armature animation_data exists.
    if src_arm.animation_data is None:
        src_arm.animation_data_create()

    for clip_name in WARRIOR_CLIPS:
        src_act = src_actions[clip_name]
        src_arm.animation_data.action = src_act
        if hasattr(src_act, "slots") and len(src_act.slots) > 0:
            src_arm.animation_data.action_slot = src_act.slots[0]

        f0 = int(round(src_act.frame_range[0]))
        f1 = int(round(src_act.frame_range[1]))
        if f1 <= f0:
            f1 = f0 + 1
        frames = list(range(f0, f1 + 1))

        # Storage: per-bone list of local quaternions + pelvis local translations.
        quat_tracks: Dict[str, List[Tuple[float, float, float, float]]] = {
            d: [] for d in all_output_bones
        }
        pelvis_loc_track: List[Tuple[float, float, float]] = []
        prev_quats: Dict[str, Optional[Quaternion]] = {d: None for d in all_output_bones}

        def compute_local_q(dst_name: str, r_target_w: Matrix, pose_w_map: Dict[str, Matrix]) -> Quaternion:
            parent_name = dst_parent_map[dst_name]
            if parent_name is None:
                r_parent_pose_w = m_dst_w3
                r_parent_rest_w = m_dst_w3
            else:
                r_parent_pose_w = pose_w_map.get(parent_name, all_dst_rest_w3[parent_name])
                r_parent_rest_w = all_dst_rest_w3[parent_name]
            r_rest_rel = r_parent_rest_w.transposed() @ dst_rest_w3[dst_name]
            r_local = (r_parent_pose_w @ r_rest_rel).transposed() @ r_target_w
            return r_local.to_quaternion().normalized()

        def forward_pose_w(dst_name: str, q_local: Quaternion, pose_w_map: Dict[str, Matrix]) -> Matrix:
            parent_name = dst_parent_map[dst_name]
            if parent_name is None:
                r_parent_pose_w = m_dst_w3
                r_parent_rest_w = m_dst_w3
            else:
                r_parent_pose_w = pose_w_map.get(parent_name, all_dst_rest_w3[parent_name])
                r_parent_rest_w = all_dst_rest_w3[parent_name]
            r_rest_rel = r_parent_rest_w.transposed() @ dst_rest_w3[dst_name]
            return r_parent_pose_w @ r_rest_rel @ q_local.to_matrix()

        for f in frames:
            bpy.context.scene.frame_set(f)
            bpy.context.view_layer.update()

            # 1. Pelvis world translation (scaled from UAL DEF-hips world delta).
            src_hips_pose_w = r_facing @ (
                m_src_w @ src_arm.pose.bones["DEF-hips"].matrix.to_translation()
            )
            delta_w = (src_hips_pose_w - src_hips_rest_w) * pelvis_scale
            dst_pelvis_pose_w = dst_pelvis_rest_w + delta_w

            # Convert to pelvis pose-bone local rest space.
            m_target = m_dst_w_inv @ Matrix.Translation(dst_pelvis_pose_w)
            p_local = (dst_pelvis_rest_local_inv @ m_target).to_translation()
            pelvis_loc_track.append((p_local.x, p_local.y, p_local.z))

            # 2. Target world rotations for every mapped bone.
            target_w3: Dict[str, Matrix] = {}
            for dst_name in dst_bone_order:
                src_name = dst_to_src[dst_name]
                src_pb = src_arm.pose.bones[src_name]
                r_src_pose_w = r_facing @ (m_src_w3 @ src_pb.matrix.to_3x3())
                r_delta_w = (
                    r_src_pose_w
                    @ src_rest_w3[src_name].transposed()
                    @ r_t_to_a[dst_name].transposed()
                )
                target_w3[dst_name] = r_delta_w @ dst_rest_w3[dst_name]

            # 3. Even 50/50 torso distribution: UAL puts ~75 deg onto DEF-spine.003 alone;
            # splitting pelvis->chest evenly across `spine` and `chest` preserves exact
            # chest world orientation while eliminating lower-back armor pinching!
            q_pelv_w = target_w3["pelvis"].to_quaternion().normalized()
            q_chst_w = target_w3["chest"].to_quaternion().normalized()
            if q_pelv_w.dot(q_chst_w) < 0.0:
                q_chst_w = -q_chst_w
            target_w3["spine"] = q_pelv_w.slerp(q_chst_w, 0.50).to_matrix()

            # 4. Solve local quaternions top-down with arm/thigh swing-twist distribution.
            dst_pose_w3: Dict[str, Matrix] = {}
            frame_quats: Dict[str, Quaternion] = {}
            for dst_name in dst_bone_order:
                q = compute_local_q(dst_name, target_w3[dst_name], dst_pose_w3)
                frame_quats[dst_name] = q
                dst_pose_w3[dst_name] = target_w3[dst_name]

            # Swing-twist distribution on BOTH arms: Rigify concentrates 150-160 deg
            # of pronation/supination twist onto DEF-forearm alone. Distribute smoothly
            # across upperarm -> upperarm_twist -> forearm -> forearm_twist -> hand
            # while keeping elbow position and hand world orientation 100% exact!
            for sfx in ("_l", "_r"):
                ua = f"upperarm{sfx}"
                uat = f"upperarm_twist{sfx}"
                fa = f"forearm{sfx}"
                fat = f"forearm_twist{sfx}"
                ha = f"hand{sfx}"

                _, _, fa_tw = swing_twist_decompose(frame_quats[fa], local_axes[fa])
                # Push 45% of axial twist onto humeral rotation (upperarm) + counter-grade on upperarm_twist.
                q_ua_new = (frame_quats[ua] @ Quaternion(local_axes[ua], 0.45 * fa_tw)).normalized()
                frame_quats[ua] = q_ua_new
                frame_quats[uat] = Quaternion(local_axes[ua], -0.22 * fa_tw).normalized()
                dst_pose_w3[ua] = forward_pose_w(ua, q_ua_new, dst_pose_w3)

                # Recompute forearm local against updated upperarm; split remaining twist
                # 45% onto forearm, 55% onto forearm_twist + hand!
                q_fa_rel = compute_local_q(fa, target_w3[fa], dst_pose_w3)
                q_fa_sw, _, fa_tw2 = swing_twist_decompose(q_fa_rel, local_axes[fa])
                q_fa_final = (q_fa_sw @ Quaternion(local_axes[fa], 0.45 * fa_tw2)).normalized()
                frame_quats[fa] = q_fa_final
                frame_quats[fat] = Quaternion(local_axes[fa], 0.55 * fa_tw2).normalized()
                dst_pose_w3[fa] = forward_pose_w(fa, q_fa_final, dst_pose_w3)

                # Recompute hand local so hand still hits its exact 100% world orientation!
                frame_quats[ha] = compute_local_q(ha, target_w3[ha], dst_pose_w3)
                dst_pose_w3[ha] = target_w3[ha]

            # Smooth thigh twist grading onto thigh_twist_l/r.
            for sfx in ("_l", "_r"):
                th = f"thigh{sfx}"
                tht = f"thigh_twist{sfx}"
                _, _, th_tw = swing_twist_decompose(frame_quats[th], local_axes[th])
                frame_quats[tht] = Quaternion(local_axes[th], -0.45 * th_tw).normalized()

            # Enforce quaternion hemisphere continuity for artifact-free glTF slerp.
            for bn in all_output_bones:
                q = frame_quats[bn]
                pq = prev_quats[bn]
                if pq is not None and q.dot(pq) < 0.0:
                    q = -q
                prev_quats[bn] = q.copy()
                quat_tracks[bn].append((q.w, q.x, q.y, q.z))

        # Create the clean target Action (temporarily named so it doesn't collide with src_act).
        new_act = bpy.data.actions.new(name=f"RETARGET__{clip_name}")
        new_act.use_fake_user = True
        cb = get_action_fcurve_bag(new_act, dst_arm)

        # Shift frames to start cleanly at 0.
        out_frames = [f - f0 for f in frames]
        write_fcurve_samples(cb, 'pose.bones["pelvis"].location', 3, out_frames, pelvis_loc_track)
        for bn in all_output_bones:
            write_fcurve_samples(
                cb,
                f'pose.bones["{bn}"].rotation_quaternion',
                4,
                out_frames,
                quat_tracks[bn],
            )
        retargeted_actions.append(new_act)
        dur = (f1 - f0) / TARGET_FPS
        print(
            f"  Retargeted {clip_name:<22} frames={len(out_frames):<3} dur={dur:.2f}s "
            f"pelvis_dy=({min(v[2] for v in pelvis_loc_track):+.2f}..{max(v[2] for v in pelvis_loc_track):+.2f})"
        )

    # 3. Clean out UAL objects and all non-retargeted actions, then rename actions to exact names!
    for o in ual_objs:
        bpy.data.objects.remove(o, do_unlink=True)
    retargeted_set = set(retargeted_actions)
    for act in list(bpy.data.actions):
        if act not in retargeted_set:
            bpy.data.actions.remove(act)
    for act in retargeted_actions:
        act.name = act.name.removeprefix("RETARGET__")

    # Bind the first clip (`Sword_Idle`) as active action and push all onto NLA strips?
    # Using export_animation_mode='ACTIONS' exports EVERY compatible Action as a separate glTF clip!
    ensure_action_slot_for_obj(bpy.data.actions["Sword_Idle"], dst_arm)
    # Reset rest pose before export so frame 0 isn't distorted if not exporting current frame.
    bpy.context.scene.frame_set(0)
    bpy.context.view_layer.update()

    # Export clean GLB preserving 2K PBR textures and all 17 clips!
    WARRIOR_MOCAP_OUT.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.export_scene.gltf(
        filepath=str(WARRIOR_MOCAP_OUT),
        export_format="GLB",
        export_yup=True,
        export_skins=True,
        export_animations=True,
        export_animation_mode="ACTIONS",
        export_anim_single_armature=True,
        export_anim_slide_to_zero=True,
        export_optimize_animation_size=False,
        export_image_format="AUTO",
        export_materials="EXPORT",
        export_texcoords=True,
        export_normals=True,
        export_tangents=True,
    )
    print(f"Exported {WARRIOR_MOCAP_OUT} ({WARRIOR_MOCAP_OUT.stat().st_size / (1024*1024):.2f} MB)")


# =============================================================================
# Deliverable 2: Athletic Fluid Dragon / Wyvern Biomechanical Animation Clips
# =============================================================================
# Reminder of exact Abyssal Wyvern local bone axes (verified from matrix_local):
#   Local +X = World +X (Right)
#   Local +Y = World +Z (Up)
#   Local +Z = World -Y (Backward; Forward = -Z)
# Right-hand rule signs:
#   +rx: spine/chest/neck/head pitch UP (rear up); legs swing FORWARD; tail drops DOWN; jaw closes
#   -rx: spine/chest/neck/head pitch DOWN (crouch); legs swing BACKWARD; tail lifts UP; jaw OPENS WIDE
#   +ry: front turns LEFT (-X); tail sweeps RIGHT (+X); wing_L sweeps BACK; wing_R sweeps FORWARD
#   -ry: front turns RIGHT (+X); tail sweeps LEFT (-X); wing_L sweeps FORWARD; wing_R sweeps BACK
#   +rz: wing_L flaps DOWN (-Y); wing_R flaps UP (+Y); torso leans LEFT
#   -rz: wing_L flaps UP (+Y); wing_R flaps DOWN (-Y); torso leans RIGHT
# Pelvis translation (local rest space):
#   (dx_right, dy_up, dz_backward) -> forward leap = negative dz, jump up = positive dy!
#
# ANTI-JITTER LAW (W8-4C):
#   Maximum authored neck/head oscillation frequency <= 1.2 Hz across ALL clips.
#   Smooth C2 phase-delayed wave propagation: pelvis -> spine_0..2 -> chest ->
#   neck_0..2 -> head -> tail_0..7. No high-frequency oscillators anywhere.

TAU = 2.0 * math.pi
MAX_HEAD_STEP_DEG_PER_FRAME = 4.5


def clamp(v: float, lo: float, hi: float) -> float:
    return max(lo, min(hi, v))


def smoothstep(e0: float, e1: float, x: float) -> float:
    t = clamp((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def smootherstep(e0: float, e1: float, x: float) -> float:
    t = clamp((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0)


def bell(t: float, t_in: float, t_peak: float, t_out: float) -> float:
    """C2 smooth asymmetric bell pulse rising on [t_in, t_peak] and falling on [t_peak, t_out]."""
    if t <= t_in or t >= t_out:
        return 0.0
    if t <= t_peak:
        return smootherstep(t_in, t_peak, t)
    return 1.0 - smootherstep(t_peak, t_out, t)


def hermite_keys(t: float, keys: List[Tuple[float, float]]) -> float:
    """C2 smooth eased interpolation through (time, value) keyframes."""
    if t <= keys[0][0]:
        return keys[0][1]
    if t >= keys[-1][0]:
        return keys[-1][1]
    for i in range(len(keys) - 1):
        t0, v0 = keys[i]
        t1, v1 = keys[i + 1]
        if t0 <= t <= t1:
            u = clamp((t - t0) / max(t1 - t0, 1e-6), 0.0, 1.0)
            s = u * u * u * (u * (u * 6.0 - 15.0) + 10.0)
            return v0 + (v1 - v0) * s
    return keys[-1][1]


def periodic_bump(w: float, center: float) -> float:
    """C2-infinite seamless periodic bump in [0, 1], peaking at phase `center`."""
    c = 0.5 + 0.5 * math.cos(w - center)
    return c * c


def add_rot(rots: Dict[str, List[float]], bone: str, rx: float = 0.0, ry: float = 0.0, rz: float = 0.0):
    cur = rots.get(bone)
    if cur is None:
        rots[bone] = [rx, ry, rz]
    else:
        cur[0] += rx
        cur[1] += ry
        cur[2] += rz


def set_wing_symmetric(
    rots: Dict[str, List[float]],
    flap_up_deg: float,
    sweep_fwd_deg: float,
    pitch_deg: float = 0.0,
    joint_prefix: str = "wing_shoulder",
    asym_l: float = 1.0,
    asym_r: float = 1.0,
):
    """Apply symmetric wing flap/sweep with verified anatomical signs:
    flap_up_deg > 0 lifts BOTH wings UP; sweep_fwd_deg > 0 flares BOTH wings FORWARD.
    """
    # Left wing: -rz = UP, -ry = FWD
    add_rot(rots, f"{joint_prefix}_l", pitch_deg * asym_l, -sweep_fwd_deg * asym_l, -flap_up_deg * asym_l)
    # Right wing: +rz = UP, +ry = FWD
    add_rot(rots, f"{joint_prefix}_r", pitch_deg * asym_r, +sweep_fwd_deg * asym_r, +flap_up_deg * asym_r)


def apply_wing_lag(
    rots: Dict[str, List[float]],
    env_fn,
    lag_step: float = 0.055,
    scales: Tuple[float, ...] = (1.0, 0.70, 0.56, 0.44, 0.30),
):
    """Apply symmetric wing env_fn(t) -> (flap_up, sweep_fwd) with phase lag down the chain."""
    joints = ("wing_shoulder", "wing_elbow", "wing_wrist", "wing_tip", "wing_claw")
    for idx, jn in enumerate(joints):
        sc = scales[idx]
        lag = lag_step * idx
        fl, sw, pit = env_fn(lag)
        set_wing_symmetric(rots, fl * sc, sw * sc, pit * sc, jn)


def apply_wing_asymmetric_lag(
    rots: Dict[str, List[float]],
    env_fn,
    lag_step: float = 0.055,
    scales: Tuple[float, ...] = (1.0, 0.72, 0.58, 0.46, 0.30),
):
    """Apply asymmetric wing env_fn(t) -> (flap_up_l, flap_up_r, sweep_fwd_l, sweep_fwd_r)."""
    joints = ("wing_shoulder", "wing_elbow", "wing_wrist", "wing_tip", "wing_claw")
    for idx, jn in enumerate(joints):
        sc = scales[idx]
        lag = lag_step * idx
        lu, ru, ls, rs = env_fn(lag)
        add_rot(rots, f"{jn}_l", 0.0, -ls * sc, -lu * sc)
        add_rot(rots, f"{jn}_r", 0.0, +rs * sc, +ru * sc)


# ---------------------------------------------------------------------------
# 1. Wyvern_Stalk_Walk (1.5 s seamless loop) — powerful wide-striding prowl
# ---------------------------------------------------------------------------
def quad_leg_cycle(phase01: float, is_front: bool, stride: float = 38.0) -> Tuple[float, float, float, float]:
    """Authentic quadruped leg cycle (phase in [0, 1)):
    0.00..0.40 = swing (lift cleanly, tuck, reach forward)
    0.40..1.00 = stance (plant flat, drive powerfully backward)
    Returns (thigh_rx, shin_rx, foot_rx, toe_rx) in degrees.
    """
    p = phase01 % 1.0
    if p < 0.40:
        u = p / 0.40
        lift = math.sin(math.pi * u)
        swing = -math.cos(math.pi * u)  # -1 (back) -> +1 (forward)
        if is_front:
            thigh = 4.0 + stride * swing + 10.0 * lift
            shin = -12.0 - 0.95 * stride * lift
            foot = 6.0 + 26.0 * lift - 6.0 * swing
            toe = -16.0 * lift
        else:
            thigh = 2.0 + 0.94 * stride * swing + 12.0 * lift
            shin = -10.0 - 0.85 * stride * lift
            foot = 8.0 + 24.0 * lift
            toe = -14.0 * lift
    else:
        u = (p - 0.40) / 0.60
        push = 1.0 - 2.0 * u
        comp = math.sin(math.pi * u)
        if is_front:
            thigh = 4.0 + stride * push
            shin = -12.0 - 12.0 * comp
            foot = 6.0 - 6.0 * push + 8.0 * comp
            toe = 4.0 * comp
        else:
            thigh = 2.0 + 0.94 * stride * push
            shin = -10.0 - 14.0 * comp
            foot = 8.0 + 10.0 * comp
            toe = 5.0 * comp
    return thigh, shin, foot, toe


def eval_wyvern_stalk_walk(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    p = (t / dur) % 1.0
    w = TAU * p
    rots: Dict[str, List[float]] = {}

    # Heavy double-frequency stride bob + lateral weight shift over supporting diagonal.
    bob = -0.065 + 0.055 * math.sin(2.0 * w - 0.4)
    lat = 0.095 * math.sin(w)
    surge = 0.045 * math.sin(2.0 * w + 0.5)
    pelvis_loc = (lat, bob, surge)

    # Pronounced hip sway & pelvic roll with hind stride.
    add_rot(rots, "pelvis", -4.0 + 4.5 * math.sin(2.0 * w), 9.5 * math.cos(w), 8.0 * math.sin(w))

    # Reptilian lateral S-curve + pronounced shoulder drop along the spine.
    add_rot(rots, "spine_0", 2.0 * math.sin(2.0 * w - 0.3), -8.5 * math.cos(w - 0.25), -3.5 * math.sin(w))
    add_rot(rots, "spine_1", 2.2 * math.sin(2.0 * w - 0.55), -9.0 * math.cos(w - 0.50), -3.8 * math.sin(w - 0.20))
    add_rot(rots, "spine_2", 2.2 * math.sin(2.0 * w - 0.8), 7.5 * math.cos(w - 0.80), 3.4 * math.sin(w - 0.40))
    add_rot(rots, "chest", 1.5 + 2.5 * math.sin(2.0 * w - 1.05), 10.5 * math.cos(w - 1.05), -7.5 * math.sin(w - 0.55))

    # Predatory low stalking head stabilized forward (<= 1.2 Hz, phase-delayed wave).
    add_rot(rots, "neck_0", -7.0 + 2.2 * math.sin(w - 0.85), -7.0 * math.cos(w - 0.95), 1.8 * math.sin(w - 0.6))
    add_rot(rots, "neck_1", 3.0 + 1.8 * math.sin(w - 1.15), -6.0 * math.cos(w - 1.10), 0.0)
    add_rot(rots, "neck_2", 5.0 - 1.6 * math.sin(w - 1.45), -4.5 * math.cos(w - 1.25), 0.0)
    add_rot(rots, "head", 5.0 - 1.8 * math.sin(w - 1.70), -3.5 * math.cos(w - 1.38), -1.6 * math.sin(w - 1.1))
    add_rot(rots, "jaw", -9.0 - 4.0 * (0.5 + 0.5 * math.sin(w - 1.2)), 0.0, 0.0)

    # 4-legged diagonal quadruped gait (FL + HR paired, FR + HL paired) with ±38° wide stride!
    for bone_suf, ph, is_f in [
        ("front_l", p + 0.00, True),
        ("hind_r", p + 0.08, False),
        ("front_r", p + 0.50, True),
        ("hind_l", p + 0.58, False),
    ]:
        th, sh, ft, to = quad_leg_cycle(ph, is_f, 38.0)
        add_rot(rots, f"thigh_{bone_suf}", th, 0.0, 0.0)
        add_rot(rots, f"shin_{bone_suf}", sh, 0.0, 0.0)
        add_rot(rots, f"foot_{bone_suf}", ft, 0.0, 0.0)
        add_rot(rots, f"toe_{bone_suf}", to, 0.0, 0.0)

    # Wings folded back predatorily & swaying rhythmically with the stride.
    set_wing_symmetric(rots, -10.0 + 7.5 * math.sin(2.0 * w - 0.45), -20.0 + 6.0 * math.sin(w - 0.2), 0.0, "wing_shoulder")
    set_wing_symmetric(rots, -14.0 + 9.5 * math.sin(2.0 * w - 0.90), -15.0 + 5.0 * math.sin(w - 0.45), 0.0, "wing_elbow")
    set_wing_symmetric(rots, -10.0 + 11.0 * math.sin(2.0 * w - 1.35), -10.0 + 4.0 * math.sin(w - 0.7), 0.0, "wing_wrist")
    set_wing_symmetric(rots, 13.0 * math.sin(2.0 * w - 1.80), 3.0 * math.sin(w - 0.9), 0.0, "wing_tip")
    set_wing_symmetric(rots, 9.0 * math.sin(2.0 * w - 2.15), 0.0, 0.0, "wing_claw")

    # Sweeping counterbalance tail S-wave propagating down tail_0..7.
    for i in range(8):
        phase = w - 0.52 * i + math.pi
        add_rot(rots, f"tail_{i}", -1.5 + 3.0 * math.sin(2.0 * w - 0.42 * i), (10.0 + 2.2 * i) * math.sin(phase), 0.0)

    return pelvis_loc, rots


# ---------------------------------------------------------------------------
# 2. Wyvern_Prowl_Idle (2.8 s seamless loop) — NEVER frozen legs!
# ---------------------------------------------------------------------------
def eval_wyvern_prowl_idle(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    w = TAU * (t / dur)
    rots: Dict[str, List[float]] = {}

    shift = math.sin(w)                      # +1 => weight loaded onto left paws
    breath = math.sin(w - 0.35)
    sway2 = math.sin(2.0 * w - 0.4)

    # Active lateral weight-shift over left/right paws + deep ribcage breathing.
    pelvis_loc = (0.115 * shift, -0.075 + 0.035 * sway2, 0.035 * math.cos(w))
    add_rot(rots, "pelvis", 2.2 * breath, 4.5 * math.sin(w - 0.25), 7.0 * shift)

    add_rot(rots, "spine_0", 2.4 * breath, 3.0 * math.sin(w - 0.45), -2.4 * shift)
    add_rot(rots, "spine_1", 2.8 * math.sin(w - 0.55), 3.4 * math.sin(w - 0.65), -2.6 * math.sin(w - 0.15))
    add_rot(rots, "spine_2", 3.4 * math.sin(w - 0.75), 3.2 * math.sin(w - 0.85), 2.4 * math.sin(w - 0.30))
    add_rot(rots, "chest", 4.2 * math.sin(w - 0.95), -3.0 * math.sin(w - 1.00), -3.2 * math.sin(w - 0.45))

    # Low-frequency predatory head scan with phase-delayed propagation.
    add_rot(rots, "neck_0", -6.5 + 2.6 * math.sin(w - 1.00), 5.5 * math.sin(w - 1.10), 1.4 * math.sin(w - 0.40))
    add_rot(rots, "neck_1", 2.2 * math.sin(w - 1.25), 6.5 * math.sin(w - 1.45), 1.4 * math.sin(w - 0.65))
    add_rot(rots, "neck_2", 4.0 + 2.2 * math.sin(w - 1.50), 5.0 * math.sin(w - 1.75), -1.6 * math.sin(w - 0.90))
    add_rot(rots, "head", 4.5 + 2.2 * math.sin(w - 1.75), 4.0 * math.sin(w - 2.00), -1.8 * math.sin(w - 1.10))
    add_rot(rots, "jaw", -10.0 - 5.0 * (0.5 + 0.5 * math.sin(w - 1.20)), 0.0, 0.0)

    # Slow majestic wing rise & settle with phase-delayed inertia.
    set_wing_symmetric(rots, 6.0 + 14.0 * math.sin(w - 0.35), -8.0 + 5.0 * math.sin(w - 0.50), 0.0, "wing_shoulder")
    set_wing_symmetric(rots, 4.0 + 13.0 * math.sin(w - 0.72), -6.0 + 5.0 * math.sin(w - 0.85), 0.0, "wing_elbow")
    set_wing_symmetric(rots, 2.0 + 12.0 * math.sin(w - 1.08), -4.0 + 4.0 * math.sin(w - 1.20), 0.0, "wing_wrist")
    set_wing_symmetric(rots, 10.0 * math.sin(w - 1.40), 2.0 * math.sin(w - 1.50), 0.0, "wing_tip")
    set_wing_symmetric(rots, 8.0 * math.sin(w - 1.65), 0.0, 0.0, "wing_claw")

    # ACTIVE legs: unloaded paws lift & re-plant, haunches flex/compress with weight transfer.
    lift_fl = periodic_bump(w, 4.35)
    lift_fr = periodic_bump(w, 1.25)
    lift_hl = periodic_bump(w, 5.05)
    lift_hr = periodic_bump(w, 1.95)
    for side, front_lift, hind_lift, sgn in (("l", lift_fl, lift_hl, -1.0), ("r", lift_fr, lift_hr, 1.0)):
        load_side = 0.5 + 0.5 * shift * (-sgn)  # left loaded when shift > 0
        unload = 1.0 - load_side
        add_rot(rots, f"thigh_front_{side}", 6.0 + 13.0 * front_lift + 5.0 * unload + 2.5 * sway2, sgn * 3.0 * math.sin(w - 0.2), 0.0)
        add_rot(rots, f"shin_front_{side}", -12.0 - 24.0 * front_lift - 6.0 * unload, 0.0, 0.0)
        add_rot(rots, f"foot_front_{side}", 8.0 + 17.0 * front_lift + 4.0 * unload, 0.0, 0.0)
        add_rot(rots, f"toe_front_{side}", -10.0 * front_lift, 0.0, 0.0)
        add_rot(rots, f"thigh_hind_{side}", 8.0 + 17.0 * hind_lift + 9.0 * load_side - 4.0 * sway2, 0.0, sgn * 2.5 * math.sin(w - 0.3))
        add_rot(rots, f"shin_hind_{side}", -14.0 - 28.0 * hind_lift - 13.0 * load_side + 5.0 * sway2, 0.0, 0.0)
        add_rot(rots, f"foot_hind_{side}", 10.0 + 19.0 * hind_lift + 6.0 * load_side, 0.0, 0.0)
        add_rot(rots, f"toe_hind_{side}", -8.0 * hind_lift, 0.0, 0.0)

    # Continuous sweeping travelling tail wave.
    for i in range(8):
        phase = w - 0.55 * i
        add_rot(rots, f"tail_{i}", (3.0 + 0.8 * i) * math.sin(phase + 0.6), (9.5 + 2.2 * i) * math.sin(phase), 0.0)

    return pelvis_loc, rots


# ---------------------------------------------------------------------------
# 3. Wyvern_Roar_WingFlare (2.3 s) — coiled crouch -> explosive rear-up ->
#    full-span wing flare (+44° with lag) -> gaping bellow (-48°, ZERO tremor!)
#    -> heavy forepaw slam (-0.7 m forward lunge) & elastic rebound.
# ---------------------------------------------------------------------------
def eval_wyvern_roar_wingflare(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    crouch = bell(t, 0.00, 0.36, 0.70)
    rear = bell(t, 0.42, 0.95, 1.72)
    roar_peak = bell(t, 0.66, 1.08, 1.55)
    slam = bell(t, 1.40, 1.62, 2.12)
    rebound = bell(t, 1.78, 1.98, 2.30)

    # Heavy forward lunge on forepaw slam: -0.7 m forward, stays committed, elastic bounce.
    lunge_fwd = -0.70 * smootherstep(1.30, 1.74, t)
    pelvis_loc = (
        0.0,
        -0.30 * crouch + 0.16 * rear - 0.20 * slam + 0.045 * rebound,
        +0.16 * crouch + 0.05 * rear + lunge_fwd,
    )

    # Rear up powerfully on grounded hind legs (+rx pitches front UP!) without hyper-stretching the ribcage.
    add_rot(rots, "pelvis", -7.0 * crouch + 20.0 * rear - 6.0 * slam + 2.0 * rebound, 0.0, 0.0)
    add_rot(rots, "spine_0", -4.5 * crouch + 7.0 * rear - 4.0 * slam, 0.0, 0.0)
    add_rot(rots, "spine_1", -4.5 * crouch + 8.0 * rear - 4.0 * slam, 0.0, 0.0)
    add_rot(rots, "spine_2", -4.0 * crouch + 8.0 * rear - 4.0 * slam, 0.0, 0.0)
    add_rot(rots, "chest", -4.0 * crouch + 7.5 * rear - 4.5 * slam, 0.0, 0.0)

    # Arched neck & gaping bellowing jaw — slow menacing head sweep (0.75 Hz, no tremor!).
    sweep = math.sin(TAU * 0.75 * (t - 0.55))
    add_rot(rots, "neck_0", -5.0 * crouch + 11.0 * rear + 5.0 * slam, 3.0 * sweep * roar_peak, 0.0)
    add_rot(rots, "neck_1", 2.0 * crouch + 12.0 * rear + 7.0 * slam, 3.5 * math.sin(TAU * 0.75 * (t - 0.70)) * roar_peak, 0.0)
    add_rot(rots, "neck_2", 7.0 * crouch + 10.0 * rear + 6.0 * slam, 3.0 * math.sin(TAU * 0.75 * (t - 0.85)) * roar_peak, 0.0)
    add_rot(rots, "head", 11.0 * crouch + 8.0 * rear + 5.0 * slam, 2.5 * math.sin(TAU * 0.75 * (t - 1.00)) * roar_peak, 0.0)
    jaw_open = -6.0 - 42.0 * roar_peak - 10.0 * slam
    add_rot(rots, "jaw", jaw_open, 0.0, 0.0)

    # HUGE full-span wing flare (+44° shoulder) with aerodynamic lag down elbow/wrist/tip.
    def wing_env(lag: float) -> Tuple[float, float, float]:
        te = t - lag
        c = bell(te, 0.00, 0.38, 0.72)
        r = bell(te, 0.40, 1.00, 1.72)
        s = bell(te, 1.38, 1.66, 2.14)
        rb = bell(te, 1.78, 1.98, 2.30)
        flap_up = -14.0 * c + 44.0 * r - 18.0 * s + 8.0 * rb
        sweep_fwd = -14.0 * c + 34.0 * r + 18.0 * s - 6.0 * rb
        pitch = 8.0 * r
        return flap_up, sweep_fwd, pitch

    apply_wing_lag(rots, wing_env, 0.06, (1.0, 0.62, 0.50, 0.42, 0.30))

    # Forelimbs lift threateningly during rear-up, then slam heavily down & forward.
    for side, sgn in (("l", -1.0), ("r", 1.0)):
        add_rot(
            rots,
            f"thigh_front_{side}",
            26.0 * crouch + 44.0 * rear + 28.0 * slam - 6.0 * rebound,
            sgn * 15.0 * rear,
            sgn * 15.0 * rear,
        )
        add_rot(rots, f"shin_front_{side}", -38.0 * crouch - 50.0 * rear - 36.0 * slam + 8.0 * rebound, 0.0, 0.0)
        add_rot(rots, f"foot_front_{side}", 16.0 * crouch - 26.0 * rear + 20.0 * slam - 4.0 * rebound, 0.0, 0.0)
        add_rot(rots, f"toe_front_{side}", 0.0 - 22.0 * rear + 8.0 * slam, 0.0, 0.0)
        add_rot(rots, f"thigh_hind_{side}", 28.0 * crouch - 24.0 * rear + 20.0 * slam - 6.0 * rebound, 0.0, 0.0)
        add_rot(rots, f"shin_hind_{side}", -36.0 * crouch + 16.0 * rear - 26.0 * slam + 8.0 * rebound, 0.0, 0.0)
        add_rot(rots, f"foot_hind_{side}", 14.0 * crouch + 8.0 * rear + 12.0 * slam - 4.0 * rebound, 0.0, 0.0)

    # Tail curves gracefully upward as counterbalance with travelling wave & slam whip.
    for i in range(8):
        lag = t - 0.045 * i
        r_l = bell(lag, 0.40, 0.95, 1.70)
        s_l = bell(lag, 1.38, 1.68, 2.14)
        add_rot(
            rots,
            f"tail_{i}",
            -(3.4 + 0.65 * i) * r_l - (4.5 + 0.85 * i) * s_l,
            (9.0 + 2.1 * i) * math.sin(TAU * 0.62 * lag) * (0.35 + 0.65 * r_l),
            0.0,
        )

    return pelvis_loc, rots


# ---------------------------------------------------------------------------
# 4. Wyvern_DoubleClaw_Swipe (2.0 s) — Explosive Lunge Claw Combo:
#    deep tiger-coil -> 2.9 m forward root-motion lunge (stays forward!) ->
#    raking right forepaw (+-40° ribcage torque, +-44° asymmetric wing sweep) ->
#    flowing left cross-cleave + full-body tail whip -> grounded recovery.
# ---------------------------------------------------------------------------
def eval_wyvern_double_claw_swipe(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    coil = bell(t, 0.00, 0.26, 0.52)
    slash_r = bell(t, 0.34, 0.60, 0.94)
    slash_l = bell(t, 0.80, 1.10, 1.52)
    settle = bell(t, 1.40, 1.66, 2.00)

    # EXPLOSIVE 2.9 m forward root-motion lunge: stays committed forward, never slides back!
    lunge_fwd = -2.90 * smootherstep(0.28, 0.98, t)
    lat = +0.20 * coil - 0.16 * slash_r + 0.18 * slash_l - 0.04 * settle
    pelvis_y = -0.34 * coil + 0.10 * slash_r + 0.08 * slash_l - 0.16 * settle
    pelvis_loc = (lat, pelvis_y, lunge_fwd)

    # Full-body torso coil & counter-twist (total ribcage torque ~ +-40°).
    twist = -26.0 * coil + 40.0 * slash_r - 42.0 * slash_l + 10.0 * settle
    add_rot(rots, "pelvis", -10.0 * coil + 8.0 * (slash_r + slash_l) - 4.0 * settle, 0.12 * twist, -7.0 * coil + 9.0 * slash_r - 9.0 * slash_l)
    add_rot(rots, "spine_0", 5.0 * (slash_r + slash_l), 0.16 * twist, 0.0)
    add_rot(rots, "spine_1", 6.0 * (slash_r + slash_l), 0.20 * twist, 0.0)
    add_rot(rots, "spine_2", 5.0 * (slash_r + slash_l), 0.22 * twist, 0.0)
    add_rot(rots, "chest", -6.0 * coil + 8.0 * (slash_r + slash_l), 0.30 * twist, -8.0 * slash_r + 8.0 * slash_l)

    # Snarling head stabilized toward the target while torso whips underneath.
    add_rot(rots, "neck_0", -4.0 + 5.0 * (slash_r + slash_l) - 4.0 * coil, -0.14 * twist, 0.0)
    add_rot(rots, "neck_1", 4.0 * (slash_r + slash_l), -0.11 * twist, 0.0)
    add_rot(rots, "head", 5.0 * (slash_r + slash_l), -0.10 * twist, 5.0 * slash_r - 5.0 * slash_l)
    add_rot(rots, "jaw", -8.0 - 4.0 * coil - 26.0 * max(slash_r, slash_l), 0.0, 0.0)

    # Right forelimb: coils high/wide, then rakes violently across forward-left.
    r_lift = 46.0 * coil + 68.0 * slash_r + 14.0 * settle
    r_sweep_y = -30.0 * coil + 44.0 * slash_r
    add_rot(rots, "thigh_front_r", r_lift, r_sweep_y, 22.0 * coil - 16.0 * slash_r)
    add_rot(rots, "shin_front_r", -58.0 * coil - 20.0 * slash_r - 20.0 * settle, 0.0, 0.0)
    add_rot(rots, "foot_front_r", -18.0 * coil - 28.0 * slash_r + 12.0 * settle, 0.0, 0.0)
    add_rot(rots, "toe_front_r", -14.0 * slash_r, 0.0, 0.0)

    # Left forelimb: plants firmly during right slash, then erupts in wide cross-cleave.
    l_lift = 16.0 * coil + 72.0 * slash_l + 14.0 * settle
    l_sweep_y = 24.0 * slash_r - 44.0 * slash_l
    add_rot(rots, "thigh_front_l", l_lift, l_sweep_y, -18.0 * slash_l)
    add_rot(rots, "shin_front_l", -20.0 * coil - 24.0 * slash_l - 22.0 * settle, 0.0, 0.0)
    add_rot(rots, "foot_front_l", 10.0 * coil - 28.0 * slash_l + 12.0 * settle, 0.0, 0.0)
    add_rot(rots, "toe_front_l", -14.0 * slash_l, 0.0, 0.0)

    # Hind legs anchor & drive the lunge forward.
    add_rot(rots, "thigh_hind_l", 22.0 * coil - 16.0 * slash_r + 26.0 * slash_l + 14.0 * settle, 0.0, 0.0)
    add_rot(rots, "shin_hind_l", -26.0 * coil + 12.0 * slash_r - 30.0 * slash_l - 16.0 * settle, 0.0, 0.0)
    add_rot(rots, "foot_hind_l", 12.0 * coil + 8.0 * slash_r + 12.0 * slash_l + 8.0 * settle, 0.0, 0.0)
    add_rot(rots, "thigh_hind_r", 18.0 * coil + 24.0 * slash_r - 16.0 * slash_l + 14.0 * settle, 0.0, 0.0)
    add_rot(rots, "shin_hind_r", -22.0 * coil - 28.0 * slash_r + 12.0 * slash_l - 16.0 * settle, 0.0, 0.0)
    add_rot(rots, "foot_hind_r", 10.0 * coil + 10.0 * slash_r + 6.0 * slash_l + 8.0 * settle, 0.0, 0.0)

    # FREE asymmetric ±44° wing counter-sweep with lag.
    def wing_env(lag: float) -> Tuple[float, float, float, float]:
        te = t - lag
        c = bell(te, 0.00, 0.28, 0.56)
        sr = bell(te, 0.34, 0.60, 0.96)
        sl = bell(te, 0.80, 1.10, 1.56)
        st = bell(te, 1.40, 1.66, 2.00)
        l_up = 24.0 * c + 44.0 * sr - 12.0 * sl + 14.0 * st
        r_up = 24.0 * c - 12.0 * sr + 44.0 * sl + 14.0 * st
        l_sw = -14.0 * c + 30.0 * sr - 26.0 * sl + 8.0 * st
        r_sw = -14.0 * c - 26.0 * sr + 30.0 * sl + 8.0 * st
        return l_up, r_up, l_sw, r_sw

    apply_wing_asymmetric_lag(rots, wing_env, 0.055, (1.0, 0.72, 0.58, 0.46, 0.30))

    # Massive tail whip counter-balancing the claw combo with smooth lag.
    for i in range(8):
        lag = t - 0.042 * i
        t_twist = (
            -24.0 * bell(lag, 0.00, 0.28, 0.56)
            + 36.0 * bell(lag, 0.34, 0.62, 0.98)
            - 42.0 * bell(lag, 0.80, 1.12, 1.62)
        )
        add_rot(rots, f"tail_{i}", -3.5 - 1.8 * math.sin(TAU * 0.70 * lag) * (0.3 + 0.7 * max(slash_r, slash_l)), -0.55 * t_twist * (1.0 + 0.13 * i), 0.0)

    return pelvis_loc, rots


# ---------------------------------------------------------------------------
# 5. Wyvern_Bite_Lunge (1.6 s) — NEW Serpentine Snap-Bite:
#    coils torso/neck sharply back (+0.45 m) -> erupts 2.6 m forward
#    (pelvis_z -> -2.6 m) in a low viper-like snapping bite (jaw -52°,
#    wings swept sleekly back for speed) -> sweeping grounded recovery.
# ---------------------------------------------------------------------------
def eval_wyvern_bite_lunge(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    coil = bell(t, 0.00, 0.30, 0.66)
    strike = bell(t, 0.38, 0.72, 1.14)
    recover = bell(t, 1.10, 1.34, 1.60)

    # Coil back +0.45 m, then erupt 3.05 m forward -> committed net -2.6 m forward!
    coil_back = 0.45 * smootherstep(0.0, 0.30, t)
    lunge_fwd = -3.05 * smootherstep(0.38, 0.98, t)
    pelvis_loc = (
        0.08 * strike - 0.05 * recover,
        -0.32 * coil + 0.06 * strike - 0.22 * recover,
        coil_back + lunge_fwd,
    )

    # Serpentine lateral S-wave through spine while thrusting low and fast.
    lateral = 13.0 * (coil - 0.85 * strike)
    add_rot(rots, "pelvis", -8.0 * coil + 8.0 * strike - 5.0 * recover, 0.25 * lateral, 0.0)
    add_rot(rots, "spine_0", -4.0 * coil + 7.0 * strike - 5.0 * recover, -0.35 * lateral, 0.0)
    add_rot(rots, "spine_1", -5.0 * coil + 8.0 * strike - 6.0 * recover, 0.30 * lateral, 0.0)
    add_rot(rots, "spine_2", -5.0 * coil + 8.0 * strike - 6.0 * recover, -0.25 * lateral, 0.0)
    add_rot(rots, "chest", -6.0 * coil + 10.0 * strike - 7.0 * recover, 0.20 * lateral, 0.0)

    # Neck coils high/back then shoots straight forward low — viper strike!
    add_rot(rots, "neck_0", 9.5 * coil - 8.0 * strike + 4.0 * recover, 0.12 * lateral, 0.0)
    add_rot(rots, "neck_1", 10.5 * coil - 9.0 * strike + 4.0 * recover, 0.10 * lateral, 0.0)
    add_rot(rots, "neck_2", 9.5 * coil - 7.0 * strike + 3.0 * recover, 0.08 * lateral, 0.0)
    add_rot(rots, "head", 8.0 * coil + 4.5 * strike + 2.0 * recover, 0.06 * lateral, 0.0)
    # Gaping viper jaw wide open (-52°) then clamp shut & snarl.
    jaw_open = -6.0 - 46.0 * bell(t, 0.22, 0.62, 0.90) - 14.0 * bell(t, 0.98, 1.22, 1.58)
    add_rot(rots, "jaw", jaw_open, 0.0, 0.0)

    # Wings swept sleekly back for speed with phase lag & coil lift.
    def wing_env(lag: float) -> Tuple[float, float, float]:
        te = t - lag
        c = bell(te, 0.00, 0.24, 0.54)
        s = bell(te, 0.30, 0.56, 1.05)
        r = bell(te, 1.05, 1.30, 1.60)
        flap_up = 26.0 * c - 14.0 * s + 6.0 * r
        sweep_fwd = -10.0 * c - 30.0 * s + 6.0 * r
        return flap_up, sweep_fwd, 4.0 * s

    apply_wing_lag(rots, wing_env, 0.055, (1.0, 0.68, 0.54, 0.42, 0.28))

    # Forelimbs: planted coil, reach forward to catch the lunge, grounded prowl recovery.
    for side, sgn in (("l", -1.0), ("r", 1.0)):
        add_rot(rots, f"thigh_front_{side}", 20.0 * coil + 40.0 * strike + 18.0 * recover, sgn * 8.0 * strike, 0.0)
        add_rot(rots, f"shin_front_{side}", -32.0 * coil - 24.0 * strike - 20.0 * recover, 0.0, 0.0)
        add_rot(rots, f"foot_front_{side}", 14.0 * coil + 12.0 * strike + 8.0 * recover, 0.0, 0.0)
        add_rot(rots, f"thigh_hind_{side}", 26.0 * coil - 30.0 * strike + 24.0 * recover, 0.0, 0.0)
        add_rot(rots, f"shin_hind_{side}", -34.0 * coil + 18.0 * strike - 28.0 * recover, 0.0, 0.0)
        add_rot(rots, f"foot_hind_{side}", 14.0 * coil - 10.0 * strike + 12.0 * recover, 0.0, 0.0)

    # Tail streams straight behind in aerodynamic wave.
    for i in range(8):
        lag = t - 0.042 * i
        s_l = bell(lag, 0.30, 0.66, 1.24)
        c_l = bell(lag, 0.00, 0.26, 0.58)
        r_l = bell(lag, 1.04, 1.30, 1.60)
        add_rot(
            rots,
            f"tail_{i}",
            -5.0 * c_l - (7.0 + 1.0 * i) * s_l - (4.0 + 0.6 * i) * r_l,
            (8.5 + 2.0 * i) * math.sin(TAU * 0.72 * lag) * (0.25 + 0.75 * s_l),
            0.0,
        )

    return pelvis_loc, rots


# ---------------------------------------------------------------------------
# 6. Wyvern_Backstep_WingDash (1.7 s) — NEW Defensive Wing-Leap Evade:
#    wings snap +48° -> -42° aerodynamic power-stroke, vaulting +3.4 m
#    BACKWARD with a +0.95 m peak arc, landing in a deep crouched haunch slide.
# ---------------------------------------------------------------------------
def eval_wyvern_backstep_wingdash(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    coil = bell(t, 0.00, 0.26, 0.50)
    power = bell(t, 0.30, 0.48, 0.74)
    land = bell(t, 0.96, 1.18, 1.56)
    rise = bell(t, 1.40, 1.56, 1.70)

    # Smooth airborne arc: 0 -> +0.95 m peak (t=0.70) -> 0 (t=1.12), C2.
    u = clamp((t - 0.28) / (1.12 - 0.28), 0.0, 1.0)
    arc = 0.5 - 0.5 * math.cos(TAU * u)
    pelvis_y = -0.38 * coil + 0.95 * arc - 0.30 * land + 0.04 * rise
    pelvis_z = +3.40 * smootherstep(0.28, 1.12, t)
    pelvis_loc = (0.0, pelvis_y, pelvis_z)

    add_rot(rots, "pelvis", -8.0 * coil + 14.0 * power + 8.0 * bell(t, 0.34, 0.66, 1.06) - 10.0 * land + 2.0 * rise, 0.0, 0.0)
    add_rot(rots, "spine_0", -5.0 * coil + 5.0 * bell(t, 0.34, 0.66, 1.06) - 5.0 * land, 0.0, 0.0)
    add_rot(rots, "spine_1", -5.0 * coil + 6.0 * bell(t, 0.34, 0.68, 1.08) - 6.0 * land, 0.0, 0.0)
    add_rot(rots, "spine_2", -4.0 * coil + 6.0 * bell(t, 0.36, 0.70, 1.10) - 6.0 * land, 0.0, 0.0)
    add_rot(rots, "chest", -5.0 * coil + 7.0 * bell(t, 0.38, 0.72, 1.12) - 7.0 * land, 0.0, 0.0)

    # Neck/head stays locked on the Warrior ahead — smooth C2, no jitter.
    add_rot(rots, "neck_0", 7.0 * coil - 5.0 * power + 6.0 * land, 0.0, 0.0)
    add_rot(rots, "neck_1", 8.0 * coil - 3.0 * power + 7.0 * land, 0.0, 0.0)
    add_rot(rots, "neck_2", 7.0 * coil + 6.0 * land, 0.0, 0.0)
    add_rot(rots, "head", 5.0 * coil + 5.0 * land, 0.0, 0.0)
    add_rot(rots, "jaw", -10.0 - 8.0 * coil - 22.0 * power - 16.0 * land, 0.0, 0.0)

    # MASSIVE +48° -> -42° aerodynamic downstroke -> braking flare -> fold.
    wing_flap_keys = [
        (0.00, 0.0),
        (0.22, 48.0),
        (0.30, 44.0),
        (0.50, -42.0),
        (0.78, 20.0),
        (1.02, 30.0),
        (1.30, -6.0),
        (1.55, 4.0),
        (1.70, 0.0),
    ]
    wing_sweep_keys = [
        (0.00, 0.0),
        (0.22, -14.0),
        (0.50, 26.0),
        (0.80, -8.0),
        (1.02, 22.0),
        (1.30, 4.0),
        (1.70, 0.0),
    ]

    def wing_env(lag: float) -> Tuple[float, float, float]:
        te = t - lag
        fl = hermite_keys(te, wing_flap_keys)
        sw = hermite_keys(te, wing_sweep_keys)
        return fl, sw, 6.0 * power

    apply_wing_lag(rots, wing_env, 0.06, (1.0, 0.52, 0.40, 0.34, 0.24))

    # Forelimbs: plants & pushes off, tucks in air, then catches the slide.
    air_env = math.sin(math.pi * u) if u > 0.0 else 0.0
    for side, sgn in (("l", -1.0), ("r", 1.0)):
        add_rot(rots, f"thigh_front_{side}", 30.0 * coil + 26.0 * air_env + 36.0 * land - 4.0 * rise, sgn * 8.0 * air_env, 0.0)
        add_rot(rots, f"shin_front_{side}", -44.0 * coil - 40.0 * air_env - 42.0 * land + 6.0 * rise, 0.0, 0.0)
        add_rot(rots, f"foot_front_{side}", 18.0 * coil - 16.0 * air_env + 18.0 * land, 0.0, 0.0)
        add_rot(rots, f"thigh_hind_{side}", 34.0 * coil - 30.0 * power + 24.0 * air_env + 36.0 * land - 4.0 * rise, 0.0, 0.0)
        add_rot(rots, f"shin_hind_{side}", -48.0 * coil + 20.0 * power - 34.0 * air_env - 42.0 * land + 6.0 * rise, 0.0, 0.0)
        add_rot(rots, f"foot_hind_{side}", 20.0 * coil - 14.0 * power + 10.0 * air_env + 18.0 * land, 0.0, 0.0)

    # Tail whips forward/up as counterbalance to the backward vault.
    for i in range(8):
        lag = t - 0.042 * i
        a_l = bell(lag, 0.30, 0.72, 1.22)
        l_l = bell(lag, 0.98, 1.22, 1.58)
        add_rot(
            rots,
            f"tail_{i}",
            -4.0 * coil - (7.0 + 1.1 * i) * a_l - (5.0 + 0.8 * i) * l_l,
            (9.0 + 2.1 * i) * math.sin(TAU * 0.68 * lag) * (0.25 + 0.75 * a_l),
            0.0,
        )

    return pelvis_loc, rots


# ---------------------------------------------------------------------------
# 7. Wyvern_WingPounce_Leap (2.2 s) — Apex Aerial Pounce:
#    deep coiled crouch -> +1.75 m high & 4.4 m forward, huge aerodynamic
#    wingbeat (+48° -> -40° -> +32° braking flare) -> heavy landing crouch.
# ---------------------------------------------------------------------------
def eval_wyvern_wing_pounce_leap(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    coil = bell(t, 0.00, 0.40, 0.64)
    land_crouch = bell(t, 1.50, 1.74, 2.20)

    t0_air, t1_air = 0.50, 1.56
    if t0_air <= t <= t1_air:
        u_air = (t - t0_air) / (t1_air - t0_air)
        parabola = 4.0 * u_air * (1.0 - u_air)
        air_env = math.sin(math.pi * u_air)
    else:
        u_air = 0.0 if t < t0_air else 1.0
        parabola = 0.0
        air_env = 0.0

    # Pelvis trajectory: deep coil -> soar +1.75 m high & lunge -4.4 m forward -> slam crouch!
    pelvis_y = -0.40 * coil + 1.75 * parabola - 0.36 * land_crouch
    pelvis_z = +0.28 * coil - 4.40 * smootherstep(t0_air, t1_air, t)
    pelvis_loc = (0.0, pelvis_y, pelvis_z)

    pitch_air = 24.0 * math.sin(TAU * u_air) * air_env if air_env > 0.0 else 0.0
    add_rot(rots, "pelvis", -7.0 * coil + pitch_air - 8.0 * land_crouch, 0.0, 0.0)

    spine_arch = -3.5 * coil + 8.0 * math.sin(math.pi * u_air) * (1.0 - 1.4 * u_air) - 3.5 * land_crouch
    add_rot(rots, "spine_0", spine_arch, 0.0, 0.0)
    add_rot(rots, "spine_1", spine_arch * 1.05, 0.0, 0.0)
    add_rot(rots, "spine_2", spine_arch * 1.05, 0.0, 0.0)
    add_rot(rots, "chest", -3.5 * coil + 9.5 * bell(t, 0.50, 0.80, 1.25) - 6.5 * bell(t, 1.15, 1.48, 1.78), 0.0, 0.0)

    # Head locked fiercely onto target throughout coil, airborne leap & landing absorption.
    add_rot(rots, "neck_0", 9.0 * coil - 5.0 * bell(t, 0.55, 0.85, 1.20) + 10.0 * bell(t, 1.15, 1.48, 1.75) + 6.0 * land_crouch, 0.0, 0.0)
    add_rot(rots, "neck_1", 10.0 * coil + 8.0 * bell(t, 1.10, 1.48, 1.80) + 8.0 * land_crouch, 0.0, 0.0)
    add_rot(rots, "neck_2", 8.0 * coil + 6.0 * bell(t, 1.10, 1.48, 1.80) + 8.0 * land_crouch, 0.0, 0.0)
    add_rot(rots, "head", 10.0 * coil + 6.0 * air_env + 8.0 * land_crouch, 0.0, 0.0)
    add_rot(rots, "jaw", -10.0 * coil - 36.0 * bell(t, 0.72, 1.25, 1.66) - 16.0 * land_crouch, 0.0, 0.0)

    # MASSIVE wingbeat cycle: +48° draw -> -40° power stroke -> +32° braking flare.
    wing_flap_keys = [
        (0.00, 0.0),
        (0.42, 48.0),
        (0.56, 38.0),
        (0.84, -40.0),
        (1.18, 32.0),
        (1.48, 12.0),
        (1.74, 26.0),
        (2.00, 4.0),
        (2.20, 0.0),
    ]
    wing_sweep_keys = [
        (0.00, 0.0),
        (0.42, -12.0),
        (0.84, 28.0),
        (1.18, -12.0),
        (1.48, 26.0),
        (1.74, 8.0),
        (2.20, 0.0),
    ]

    def wing_env(lag: float) -> Tuple[float, float, float]:
        te = t - lag
        return hermite_keys(te, wing_flap_keys), hermite_keys(te, wing_sweep_keys), 8.0 * air_env

    apply_wing_lag(rots, wing_env, 0.06, (1.0, 0.48, 0.38, 0.32, 0.25))

    # Forelimbs: deeply crouched -> tucked on launch -> reaching aggressively -> heavy landing.
    tuck_launch = bell(t, 0.50, 0.76, 1.12)
    reach_strike = bell(t, 0.96, 1.38, 1.68)
    for side, sgn in (("l", -1.0), ("r", 1.0)):
        add_rot(
            rots,
            f"thigh_front_{side}",
            36.0 * coil + 24.0 * tuck_launch + 56.0 * reach_strike + 34.0 * land_crouch,
            sgn * 10.0 * reach_strike,
            sgn * 8.0 * reach_strike,
        )
        add_rot(rots, f"shin_front_{side}", -54.0 * coil - 58.0 * tuck_launch - 10.0 * reach_strike - 48.0 * land_crouch, 0.0, 0.0)
        add_rot(rots, f"foot_front_{side}", 22.0 * coil - 20.0 * tuck_launch - 24.0 * reach_strike + 22.0 * land_crouch, 0.0, 0.0)

        kick_back = bell(t, 0.50, 0.88, 1.32)
        prep_land = bell(t, 1.18, 1.48, 1.72)
        add_rot(rots, f"thigh_hind_{side}", 38.0 * coil - 42.0 * kick_back + 32.0 * prep_land + 34.0 * land_crouch, 0.0, 0.0)
        add_rot(rots, f"shin_hind_{side}", -52.0 * coil + 24.0 * kick_back - 26.0 * prep_land - 46.0 * land_crouch, 0.0, 0.0)
        add_rot(rots, f"foot_hind_{side}", 20.0 * coil - 18.0 * kick_back + 14.0 * prep_land + 18.0 * land_crouch, 0.0, 0.0)

    # Tail streams behind in aerodynamic whip.
    for i in range(8):
        lag = t - 0.045 * i
        a_l = bell(lag, 0.50, 1.04, 1.62)
        l_l = bell(lag, 1.48, 1.78, 2.20)
        add_rot(
            rots,
            f"tail_{i}",
            -5.0 * coil + (-9.0 - 1.2 * i) * a_l + (-10.0 - 1.5 * i) * l_l,
            (9.5 + 2.2 * i) * math.sin(TAU * lag / 1.1) * (0.2 + 0.8 * a_l),
            0.0,
        )

    return pelvis_loc, rots


# ---------------------------------------------------------------------------
# 8. Wyvern_Stagger_Recoil (1.7 s): heavy kinetic knockback sliding +1.6 m
#    backward, chest/head snapping cleanly back ONCE (ZERO 3.8 Hz head-shake!),
#    wings flaring defensively, then snarling grounded recovery.
# ---------------------------------------------------------------------------
def eval_wyvern_stagger_recoil(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    impact = bell(t, 0.00, 0.38, 0.92)
    stumble = bell(t, 0.44, 0.86, 1.34)
    recover = bell(t, 1.10, 1.38, 1.70)

    # Heavy kinetic knockback slide: +1.6 m backward, stays committed.
    pelvis_loc = (
        +0.16 * impact - 0.10 * stumble,
        -0.16 * impact - 0.24 * stumble - 0.10 * recover,
        +1.60 * smootherstep(0.0, 0.58, t),
    )

    add_rot(rots, "pelvis", 13.0 * impact - 5.0 * stumble, -12.0 * impact + 7.0 * stumble, -12.0 * impact + 7.0 * stumble)
    add_rot(rots, "spine_0", 9.0 * impact - 6.0 * recover, -7.0 * impact, -5.0 * impact)
    add_rot(rots, "spine_1", 11.0 * impact - 5.0 * recover, -9.0 * impact + 5.0 * stumble, 0.0)
    add_rot(rots, "spine_2", 11.0 * impact, -9.0 * impact + 7.0 * stumble, 0.0)
    add_rot(rots, "chest", 13.0 * impact - 8.0 * recover, -11.0 * impact + 9.0 * stumble, -9.0 * impact + 7.0 * stumble)

    # Clean single head/neck snap-back + slow 0.72 Hz dazed sway (ZERO high-freq shake).
    sway_n0 = math.sin(TAU * 0.72 * (t - 0.35))
    sway_n1 = math.sin(TAU * 0.72 * (t - 0.50))
    sway_h = math.sin(TAU * 0.72 * (t - 0.65))
    add_rot(rots, "neck_0", 15.0 * impact - 8.0 * recover, -12.0 * impact + 3.5 * sway_n0 * stumble, 2.0 * sway_n0 * stumble)
    add_rot(rots, "neck_1", 15.0 * impact - 6.0 * recover, -11.0 * impact + 4.0 * sway_n1 * stumble, 2.0 * sway_n1 * stumble)
    add_rot(rots, "neck_2", 13.0 * impact - 3.0 * recover, -9.0 * impact + 4.0 * sway_h * stumble, -1.5 * sway_h * stumble)
    add_rot(rots, "head", 16.0 * impact - 7.0 * recover, -9.0 * impact + 3.5 * sway_h * stumble, -3.5 * impact + 2.5 * sway_h * stumble)
    add_rot(rots, "jaw", -34.0 * impact - 12.0 * stumble - 8.0 * recover, 0.0, 0.0)

    # Front-left leg buckles sharply; front-right scrambles to brace.
    add_rot(rots, "thigh_front_l", 34.0 * impact + 26.0 * stumble + 10.0 * recover, -14.0 * impact, -16.0 * impact)
    add_rot(rots, "shin_front_l", -58.0 * impact - 42.0 * stumble - 14.0 * recover, 0.0, 0.0)
    add_rot(rots, "foot_front_l", -14.0 * impact + 16.0 * stumble, 0.0, 0.0)
    add_rot(rots, "thigh_front_r", 16.0 * impact + 22.0 * stumble, 12.0 * impact, 10.0 * impact)
    add_rot(rots, "shin_front_r", -26.0 * impact - 30.0 * stumble, 0.0, 0.0)
    add_rot(rots, "foot_front_r", 14.0 * impact + 14.0 * stumble, 0.0, 0.0)

    for side in ("l", "r"):
        add_rot(rots, f"thigh_hind_{side}", 18.0 * impact + 24.0 * stumble + 10.0 * recover, 0.0, 0.0)
        add_rot(rots, f"shin_hind_{side}", -26.0 * impact - 32.0 * stumble - 12.0 * recover, 0.0, 0.0)
        add_rot(rots, f"foot_hind_{side}", 12.0 * impact + 10.0 * stumble + 6.0 * recover, 0.0, 0.0)

    # Asymmetrical defensive wing balance flare with phase lag.
    def wing_env(lag: float) -> Tuple[float, float, float, float]:
        te = t - lag
        im = bell(te, 0.0, 0.28, 0.82)
        st = bell(te, 0.48, 0.90, 1.46)
        fl_l = 36.0 * im - 12.0 * st
        fl_r = 26.0 * im + 26.0 * st
        sw_l = -22.0 * im + 18.0 * st
        sw_r = 20.0 * im - 14.0 * st
        return fl_l, fl_r, sw_l, sw_r

    apply_wing_asymmetric_lag(rots, wing_env, 0.055, (1.0, 0.72, 0.58, 0.48, 0.32))

    # Tail lashes smoothly for balance.
    for i in range(8):
        lag = t - 0.042 * i
        im = bell(lag, 0.0, 0.28, 0.88)
        st = bell(lag, 0.45, 0.92, 1.56)
        add_rot(
            rots,
            f"tail_{i}",
            (-7.0 - 1.3 * i) * im + 5.0 * st,
            -(11.0 + 2.0 * i) * im + (10.0 + 1.8 * i) * st,
            0.0,
        )

    return pelvis_loc, rots


WYVERN_CLIPS = [
    ("Wyvern_Prowl_Idle", 2.8, eval_wyvern_prowl_idle),
    ("Wyvern_Stalk_Walk", 1.5, eval_wyvern_stalk_walk),
    ("Wyvern_Roar_WingFlare", 2.3, eval_wyvern_roar_wingflare),
    ("Wyvern_DoubleClaw_Swipe", 2.0, eval_wyvern_double_claw_swipe),
    ("Wyvern_Bite_Lunge", 1.6, eval_wyvern_bite_lunge),
    ("Wyvern_Backstep_WingDash", 1.7, eval_wyvern_backstep_wingdash),
    ("Wyvern_WingPounce_Leap", 2.2, eval_wyvern_wing_pounce_leap),
    ("Wyvern_Stagger_Recoil", 1.7, eval_wyvern_stagger_recoil),
]


def _quat_rotvec_deg(q_prev: Quaternion, q_cur: Quaternion) -> Vector:
    """Relative rotation vector (degrees) taking q_prev -> q_cur, canonical hemisphere."""
    d = q_cur @ q_prev.conjugated()
    if d.w < 0.0:
        d = -d
    v = Vector((d.x, d.y, d.z))
    s = v.length
    ang = 2.0 * math.atan2(s, max(d.w, 1e-9))
    if s < 1e-10:
        return Vector((0.0, 0.0, 0.0))
    return v * (math.degrees(ang) / s)


def assert_wyvern_head_anti_jitter(clip_name: str, sorted_bones: List[str], bone_quats: Dict[str, List[Tuple[float, float, float, float]]]) -> Tuple[float, int]:
    """Mathematical anti-jitter gate across neck_0..2 + head:
    max frame-to-frame angular delta < 4.5 deg/frame and ZERO significant sign-flip oscillation.
    Returns (max_step_deg, oscillation_reversals).
    """
    restricted = ("neck_0", "neck_1", "neck_2", "head")
    worst_step = 0.0
    worst_bone = "-"
    worst_rev = 0
    worst_rev_bone = "-"
    for bn in restricted:
        if bn not in bone_quats or len(bone_quats[bn]) < 2:
            continue
        qs = [Quaternion(q) for q in bone_quats[bn]]
        deltas: List[Vector] = []
        for i in range(1, len(qs)):
            rv = _quat_rotvec_deg(qs[i - 1], qs[i])
            deltas.append(rv)
            step = rv.length
            if step > worst_step:
                worst_step = step
                worst_bone = bn
        # Significant sign-flip oscillation: consecutive large opposite-signed deltas on an axis.
        for comp in range(3):
            vals = [d[comp] for d in deltas]
            m = max((abs(v) for v in vals), default=0.0)
            if m < 1e-4:
                continue
            revs = 0
            for i in range(1, len(vals)):
                if vals[i] * vals[i - 1] < 0.0 and abs(vals[i]) > 0.35 * m and abs(vals[i - 1]) > 0.35 * m:
                    revs += 1
            if revs > worst_rev:
                worst_rev = revs
                worst_rev_bone = bn
    print(
        f"    [anti-jitter] {clip_name:<26} head_max_step={worst_step:.3f} deg/frame ({worst_bone}) "
        f"sign_flip_reversals={worst_rev} ({worst_rev_bone})  [limits: <{MAX_HEAD_STEP_DEG_PER_FRAME} deg/frame, 0 reversals]"
    )
    if worst_step >= MAX_HEAD_STEP_DEG_PER_FRAME:
        raise RuntimeError(
            f"ANTI-JITTER FAILURE in {clip_name}: {worst_bone} frame delta {worst_step:.3f} deg/frame >= {MAX_HEAD_STEP_DEG_PER_FRAME}"
        )
    if worst_rev != 0:
        raise RuntimeError(
            f"ANTI-JITTER FAILURE in {clip_name}: {worst_rev_bone} has {worst_rev} significant sign-flip oscillation reversals"
        )
    return worst_step, worst_rev


def author_wyvern_mocap():
    print("\n=== Deliverable 2: Authoring 8 Athletic Fluid Wyvern Clips (W8-4C) ===")
    clear_scene()
    bpy.ops.import_scene.gltf(filepath=str(WYVERN_RIGGED))
    arm = next(o for o in bpy.data.objects if o.type == "ARMATURE")
    arm.name = "abyssal_wyvern_skin"

    for pb in arm.pose.bones:
        pb.rotation_mode = "QUATERNION"

    valid_bones = set(arm.pose.bones.keys())
    authored_actions: List[bpy.types.Action] = []
    global_head_max = 0.0

    for clip_name, dur_s, eval_fn in WYVERN_CLIPS:
        n_frames = int(round(dur_s * TARGET_FPS))
        frames = list(range(0, n_frames + 1))

        pelvis_locs: List[Tuple[float, float, float]] = []
        bone_quats: Dict[str, List[Tuple[float, float, float, float]]] = {}
        prev_quats: Dict[str, Optional[Quaternion]] = {}

        # First evaluate all frames to discover animated bone set cleanly.
        frame_evals = []
        animated_bones = set()
        for f in frames:
            t = f / float(TARGET_FPS)
            ploc, rots = eval_fn(t, dur_s)
            frame_evals.append((ploc, rots))
            for bn in rots.keys():
                if bn in valid_bones:
                    animated_bones.add(bn)

        sorted_bones = sorted(animated_bones)
        for bn in sorted_bones:
            bone_quats[bn] = []
            prev_quats[bn] = None

        ground_check_bones = [
            bn for bn in (
                "claw_front_l", "claw_front_r", "toe_front_l", "toe_front_r",
                "claw_hind_l", "claw_hind_r", "toe_hind_l", "toe_hind_r",
                "tail_5", "tail_6", "tail_7",
            )
            if bn in valid_bones
        ]

        min_ploc_z = 0.0
        max_ploc_z = 0.0
        # Detach any previously authored action so depsgraph evaluation uses our
        # explicitly assigned pose bone values (never a stale action's frame 0).
        if arm.animation_data is not None:
            arm.animation_data.action = None
        for ploc, rots in frame_evals:
            min_ploc_z = min(min_ploc_z, ploc[2])
            max_ploc_z = max(max_ploc_z, ploc[2])
            for pb in arm.pose.bones:
                pb.location = (0.0, 0.0, 0.0)
                pb.rotation_quaternion = Quaternion((1.0, 0.0, 0.0, 0.0))
            arm.pose.bones["pelvis"].location = ploc
            frame_q: Dict[str, Quaternion] = {}
            for bn in sorted_bones:
                rx, ry, rz = rots.get(bn, (0.0, 0.0, 0.0))
                q = Euler((math.radians(rx), math.radians(ry), math.radians(rz)), "XYZ").to_quaternion().normalized()
                frame_q[bn] = q
                arm.pose.bones[bn].rotation_quaternion = q
            bpy.context.view_layer.update()

            min_z = min((arm.matrix_world @ arm.pose.bones[bn].matrix.to_translation()).z for bn in ground_check_bones)
            lift_y = max(0.0, 0.058 - min_z)
            adj_loc = (ploc[0], ploc[1] + lift_y, ploc[2])
            pelvis_locs.append(adj_loc)

            for bn in sorted_bones:
                q = frame_q[bn]
                pq = prev_quats[bn]
                if pq is not None and q.dot(pq) < 0.0:
                    q = -q
                prev_quats[bn] = q.copy()
                bone_quats[bn].append((q.w, q.x, q.y, q.z))

        # Mathematical anti-jitter gate for neck_0..2 + head!
        clip_head_max, _ = assert_wyvern_head_anti_jitter(clip_name, sorted_bones, bone_quats)
        global_head_max = max(global_head_max, clip_head_max)

        # Seamless loop check: first frame == last frame for looping locomotion clips.
        if clip_name in ("Wyvern_Prowl_Idle", "Wyvern_Stalk_Walk"):
            max_loop_err = 0.0
            for bn in sorted_bones:
                q0 = Quaternion(bone_quats[bn][0])
                q1 = Quaternion(bone_quats[bn][-1])
                max_loop_err = max(max_loop_err, q0.rotation_difference(q1).angle)
            pel_err = max(abs(pelvis_locs[0][i] - pelvis_locs[-1][i]) for i in range(3))
            print(f"    [loop-seam]   {clip_name:<26} max_bone_err={math.degrees(max_loop_err):.4f} deg pelvis_err={pel_err*1000:.3f} mm")
            if math.degrees(max_loop_err) > 0.05 or pel_err > 0.001:
                raise RuntimeError(f"{clip_name} is not seamless: bone {math.degrees(max_loop_err):.4f} deg, pelvis {pel_err:.5f} m")

        act = bpy.data.actions.new(name=clip_name)
        act.use_fake_user = True
        cb = get_action_fcurve_bag(act, arm)
        write_fcurve_samples(cb, 'pose.bones["pelvis"].location', 3, frames, pelvis_locs)
        for bn in sorted_bones:
            write_fcurve_samples(cb, f'pose.bones["{bn}"].rotation_quaternion', 4, frames, bone_quats[bn])
        authored_actions.append(act)
        print(
            f"  Authored {clip_name:<26} frames={len(frames):<3} dur={dur_s:.2f}s "
            f"bones={len(sorted_bones):<2} pelvis_z=({min_ploc_z:+.2f}..{max_ploc_z:+.2f} m)"
        )

    ensure_action_slot_for_obj(bpy.data.actions["Wyvern_Prowl_Idle"], arm)
    bpy.context.scene.frame_set(0)
    bpy.context.view_layer.update()

    WYVERN_MOCAP_OUT.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.export_scene.gltf(
        filepath=str(WYVERN_MOCAP_OUT),
        export_format="GLB",
        export_yup=True,
        export_skins=True,
        export_animations=True,
        export_animation_mode="ACTIONS",
        export_anim_single_armature=True,
        export_anim_slide_to_zero=True,
        export_optimize_animation_size=False,
        export_image_format="AUTO",
        export_materials="EXPORT",
        export_texcoords=True,
        export_normals=True,
        export_tangents=True,
    )
    print(f"Exported {WYVERN_MOCAP_OUT} ({WYVERN_MOCAP_OUT.stat().st_size / (1024*1024):.2f} MB)")
    print(f"W8-4C Wyvern anti-jitter PASS: global neck/head max step = {global_head_max:.3f} deg/frame (< {MAX_HEAD_STEP_DEG_PER_FRAME}), 0 sign-flip oscillations")


def main():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    only = argv[0] if argv else "all"
    if only in ("all", "warrior"):
        retarget_warrior_mocap()
    if only in ("all", "wyvern"):
        author_wyvern_mocap()
    print("\nW8-4C retarget_ual_mocap.py finished cleanly!")


if __name__ == "__main__":
    main()
