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
# Deliverable 2: Organic Fluid Dragon / Wyvern Biomechanical Animation Clips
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


def clamp(v: float, lo: float, hi: float) -> float:
    return max(lo, min(hi, v))


def smoothstep(e0: float, e1: float, x: float) -> float:
    t = clamp((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def smootherstep(e0: float, e1: float, x: float) -> float:
    t = clamp((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0)


def bell(t: float, t_in: float, t_peak: float, t_out: float) -> float:
    """Smooth asymmetric bell pulse rising on [t_in, t_peak] and falling on [t_peak, t_out]."""
    if t <= t_in or t >= t_out:
        return 0.0
    if t <= t_peak:
        return smootherstep(t_in, t_peak, t)
    return 1.0 - smootherstep(t_peak, t_out, t)


def hermite_keys(t: float, keys: List[Tuple[float, float]]) -> float:
    """Smooth C1 Catmull-Rom / cubic ease interpolation through (time, value) keyframes."""
    if t <= keys[0][0]:
        return keys[0][1]
    if t >= keys[-1][0]:
        return keys[-1][1]
    for i in range(len(keys) - 1):
        t0, v0 = keys[i]
        t1, v1 = keys[i + 1]
        if t0 <= t <= t1:
            u = (t - t0) / max(t1 - t0, 1e-6)
            s = u * u * (3.0 - 2.0 * u)
            return v0 + (v1 - v0) * s
    return keys[-1][1]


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


def eval_wyvern_prowl_idle(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    w = 2.0 * math.pi * (t / dur)
    rots: Dict[str, List[float]] = {}

    breath = math.sin(w)
    breath2 = math.sin(w - 0.5)
    sway = math.sin(w * 0.5 + 0.3) if False else math.sin(w)  # exact 1-cycle seamless loop!
    scan = math.sin(w - 0.8)

    # Subtle grounded breathing bob & lateral weight shift.
    pelvis_loc = (0.025 * math.sin(w), -0.025 + 0.032 * breath, 0.015 * math.cos(w))
    add_rot(rots, "pelvis", 1.8 * breath, 2.2 * scan, 1.6 * math.sin(w))

    # Living ribcage expansion / spine breathing wave.
    add_rot(rots, "spine_0", 2.2 * breath, 2.5 * math.sin(w - 0.25), 0.0)
    add_rot(rots, "spine_1", 2.8 * breath2, 3.0 * math.sin(w - 0.45), 0.0)
    add_rot(rots, "spine_2", 3.2 * math.sin(w - 0.7), 3.0 * math.sin(w - 0.65), 0.0)
    add_rot(rots, "chest", 3.5 * math.sin(w - 0.9), -2.5 * scan, 1.5 * math.cos(w))

    # Predatory head sway & breathing jaw.
    add_rot(rots, "neck_0", -3.0 + 3.2 * math.sin(w - 1.0), 6.0 * scan, 1.5 * math.sin(w))
    add_rot(rots, "neck_1", 2.5 * math.sin(w - 1.3), 7.5 * math.sin(w - 1.1), 1.8 * math.sin(w - 0.4))
    add_rot(rots, "neck_2", 2.0 * math.sin(w - 1.6), 6.0 * math.sin(w - 1.4), -2.0 * scan)
    add_rot(rots, "head", 2.5 + 3.0 * math.sin(w - 1.8), 5.0 * math.sin(w - 1.6), -2.2 * scan)
    add_rot(rots, "jaw", -9.0 - 5.5 * (0.5 + 0.5 * math.sin(w - 1.2)), 0.0, 0.0)

    # Gentle wing-tip breathing sigh with phase lag.
    set_wing_symmetric(rots, -4.0 + 5.5 * math.sin(w - 0.3), -6.0 + 3.5 * math.sin(w - 0.4), 0.0, "wing_shoulder")
    set_wing_symmetric(rots, -6.0 + 8.0 * math.sin(w - 0.75), -5.0 + 4.0 * math.sin(w - 0.8), 0.0, "wing_elbow")
    set_wing_symmetric(rots, -5.0 + 10.0 * math.sin(w - 1.25), -3.0 + 4.0 * math.sin(w - 1.2), 0.0, "wing_wrist")
    set_wing_symmetric(rots, 12.0 * math.sin(w - 1.75), 3.0 * math.sin(w - 1.6), 0.0, "wing_tip")
    set_wing_symmetric(rots, 10.0 * math.sin(w - 2.1), 0.0, 0.0, "wing_claw")

    # Subtle knee flex absorbing breathing bob so paws remain planted.
    knee_c = 3.5 * (1.0 - breath)
    for side in ("l", "r"):
        add_rot(rots, f"thigh_front_{side}", 4.0 + knee_c, 0.0, 0.0)
        add_rot(rots, f"shin_front_{side}", -5.0 - 1.3 * knee_c, 0.0, 0.0)
        add_rot(rots, f"foot_front_{side}", 2.0 + 0.5 * knee_c, 0.0, 0.0)
        add_rot(rots, f"thigh_hind_{side}", 3.0 + 0.9 * knee_c, 0.0, 0.0)
        add_rot(rots, f"shin_hind_{side}", -4.0 - 1.1 * knee_c, 0.0, 0.0)
        add_rot(rots, f"foot_hind_{side}", 2.0 + 0.4 * knee_c, 0.0, 0.0)

    # Continuous travelling S-wave down tail_0..7!
    for i in range(8):
        phase = w - 0.58 * i
        amp_y = 6.5 + 1.8 * i
        amp_x = 3.2 + 0.9 * i
        add_rot(rots, f"tail_{i}", amp_x * math.sin(phase + 0.5), amp_y * math.sin(phase), 0.0)

    return pelvis_loc, rots


def quad_leg_cycle(phase01: float, is_front: bool) -> Tuple[float, float, float, float]:
    """Authentic quadruped leg cycle (phase in [0, 1)):
    0.00..0.40 = swing (lift, tuck, reach forward)
    0.40..1.00 = stance (plant, push backward)
    Returns (thigh_rx, shin_rx, foot_rx, toe_rx) in degrees.
    """
    p = phase01 % 1.0
    if p < 0.40:
        u = p / 0.40  # 0..1 swing
        lift = math.sin(math.pi * u)
        swing = -math.cos(math.pi * u)  # -1 -> +1
        if is_front:
            thigh = 4.0 + 28.0 * swing + 10.0 * lift
            shin = -10.0 - 38.0 * lift
            foot = 6.0 + 24.0 * lift - 6.0 * swing
            toe = -14.0 * lift
        else:
            thigh = 2.0 + 24.0 * swing + 12.0 * lift
            shin = -8.0 - 34.0 * lift
            foot = 8.0 + 22.0 * lift
            toe = -12.0 * lift
    else:
        u = (p - 0.40) / 0.60  # 0..1 stance
        push = 1.0 - 2.0 * u  # +1 -> -1
        mid_compress = math.sin(math.pi * u)
        if is_front:
            thigh = 4.0 + 28.0 * push
            shin = -10.0 - 10.0 * mid_compress
            foot = 6.0 - 6.0 * push + 8.0 * mid_compress
            toe = 4.0 * mid_compress
        else:
            thigh = 2.0 + 24.0 * push
            shin = -8.0 - 12.0 * mid_compress
            foot = 8.0 + 10.0 * mid_compress
            toe = 5.0 * mid_compress
    return thigh, shin, foot, toe


def eval_wyvern_stalk_walk(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    p = (t / dur) % 1.0
    w = 2.0 * math.pi * p
    rots: Dict[str, List[float]] = {}

    # Heavy double-frequency stride bob + lateral weight shift over supporting diagonal.
    bob = -0.05 + 0.055 * math.sin(2.0 * w - 0.4)
    lat = 0.075 * math.sin(w)
    pelvis_loc = (lat, bob, 0.03 * math.sin(2.0 * w))

    # Pelvis rolls & yaws with hind stride.
    add_rot(rots, "pelvis", -3.0 + 3.5 * math.sin(2.0 * w), 7.5 * math.cos(w), 5.5 * math.sin(w))

    # Reptilian lateral S-curve along spine!
    add_rot(rots, "spine_0", 2.0 * math.sin(2.0 * w - 0.3), -6.5 * math.cos(w - 0.2), -2.5 * math.sin(w))
    add_rot(rots, "spine_1", 2.5 * math.sin(2.0 * w - 0.6), -7.0 * math.cos(w - 0.5), -3.0 * math.sin(w - 0.3))
    add_rot(rots, "spine_2", 2.5 * math.sin(2.0 * w - 0.9), 6.0 * math.cos(w - 0.8), 3.0 * math.sin(w - 0.5))
    add_rot(rots, "chest", 2.0 + 3.0 * math.sin(2.0 * w - 1.1), 8.0 * math.cos(w - 1.0), -5.0 * math.sin(w - 0.4))

    # Predatory low stalking head stabilized forward!
    add_rot(rots, "neck_0", -6.0 + 3.0 * math.sin(2.0 * w - 1.4), -5.5 * math.cos(w - 1.0), 2.0 * math.sin(w))
    add_rot(rots, "neck_1", 3.0 + 2.5 * math.sin(2.0 * w - 1.7), -5.0 * math.cos(w - 1.1), 0.0)
    add_rot(rots, "neck_2", 5.0 - 2.0 * math.sin(2.0 * w - 2.0), -3.0 * math.cos(w - 1.2), 0.0)
    add_rot(rots, "head", 4.0 - 2.5 * math.sin(2.0 * w - 2.2), -2.0 * math.cos(w - 1.2), -2.0 * math.sin(w))
    add_rot(rots, "jaw", -8.0 - 3.5 * (0.5 + 0.5 * math.sin(2.0 * w)), 0.0, 0.0)

    # 4-legged diagonal quadruped gait (FL + HR paired, FR + HL paired).
    for bone_suf, ph, is_f in [
        ("front_l", p + 0.00, True),
        ("hind_r", p + 0.08, False),
        ("front_r", p + 0.50, True),
        ("hind_l", p + 0.58, False),
    ]:
        th, sh, ft, to = quad_leg_cycle(ph, is_f)
        add_rot(rots, f"thigh_{bone_suf}", th, 0.0, 0.0)
        add_rot(rots, f"shin_{bone_suf}", sh, 0.0, 0.0)
        add_rot(rots, f"foot_{bone_suf}", ft, 0.0, 0.0)
        add_rot(rots, f"toe_{bone_suf}", to, 0.0, 0.0)

    # Wings folded back predatorily & bobbing softly with stride!
    set_wing_symmetric(rots, -10.0 + 5.5 * math.sin(2.0 * w - 0.5), -18.0 + 4.0 * math.sin(w), 0.0, "wing_shoulder")
    set_wing_symmetric(rots, -14.0 + 8.0 * math.sin(2.0 * w - 1.0), -14.0, 0.0, "wing_elbow")
    set_wing_symmetric(rots, -10.0 + 10.0 * math.sin(2.0 * w - 1.5), -10.0, 0.0, "wing_wrist")
    set_wing_symmetric(rots, 12.0 * math.sin(2.0 * w - 2.0), -5.0, 0.0, "wing_tip")

    # Counter-balancing fluid tail S-wave.
    for i in range(8):
        phase = w - 0.55 * i + math.pi
        add_rot(rots, f"tail_{i}", -1.5 + 3.5 * math.sin(2.0 * w - 0.45 * i), (8.5 + 1.8 * i) * math.sin(phase), 0.0)

    return pelvis_loc, rots


def eval_wyvern_roar_wingflare(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    # Phase envelopes:
    # 0.00-0.45s crouch anticipation; 0.45-1.38s explosive rear-up & roar; 1.38-1.80s slam; 1.80-2.20s settle.
    crouch = bell(t, 0.00, 0.34, 0.62)
    rear = bell(t, 0.38, 0.92, 1.62)
    slam = bell(t, 1.46, 1.68, 2.15)
    roar_peak = bell(t, 0.62, 1.02, 1.48)
    tremor = math.sin(2.0 * math.pi * 11.0 * t) * roar_peak

    pelvis_y = -0.26 * crouch + 0.12 * rear - 0.18 * slam
    pelvis_z = +0.14 * crouch + 0.10 * rear - 0.06 * slam
    pelvis_loc = (0.0, pelvis_y, pelvis_z)

    # Rear up powerfully on grounded hind legs (+rx pitches front UP!) with clean ribcage volume.
    add_rot(rots, "pelvis", -6.0 * crouch + 20.0 * rear - 5.0 * slam, 2.0 * tremor, 0.0)
    add_rot(rots, "spine_0", -4.0 * crouch + 9.0 * rear - 3.0 * slam, 0.0, 0.0)
    add_rot(rots, "spine_1", -4.0 * crouch + 10.0 * rear - 3.0 * slam, 0.0, 0.0)
    add_rot(rots, "spine_2", -4.0 * crouch + 10.0 * rear - 3.0 * slam, 0.0, 0.0)
    add_rot(rots, "chest", -4.0 * crouch + 9.0 * rear - 4.0 * slam, 0.0, 0.0)

    # Arched neck & wide-open snapping jaws (keep head powerfully elevated on slam!).
    add_rot(rots, "neck_0", -4.0 * crouch + 11.0 * rear + 4.0 * slam, 3.0 * tremor, 0.0)
    add_rot(rots, "neck_1", 2.0 * crouch + 12.0 * rear + 6.0 * slam, -3.5 * tremor, 0.0)
    add_rot(rots, "neck_2", 8.0 * crouch + 10.0 * rear + 6.0 * slam, 2.5 * tremor, 0.0)
    add_rot(rots, "head", 12.0 * crouch + 8.0 * rear + 2.5 * tremor + 4.0 * slam, 4.0 * math.sin(2.0 * math.pi * 1.4 * t) * roar_peak, 0.0)
    # Jaw OPENS with NEGATIVE rx!
    jaw_open = -6.0 - 40.0 * roar_peak - 5.0 * tremor - 12.0 * slam
    add_rot(rots, "jaw", jaw_open, 0.0, 0.0)

    # HUGE full-span wing flare with 0.06-0.18 s kinematic phase lag down the wing!
    # Keep crouch back-sweep moderate (-10 deg) so wing membranes never graze behind the back.
    def wing_env(t_eval: float) -> Tuple[float, float]:
        c = bell(t_eval, 0.00, 0.34, 0.62)
        r = bell(t_eval, 0.38, 0.96, 1.62)
        s = bell(t_eval, 1.46, 1.72, 2.18)
        flap_up = -12.0 * c + 34.0 * r - 14.0 * s
        sweep_fwd = -10.0 * c + 28.0 * r + 14.0 * s
        return flap_up, sweep_fwd

    fl0, sw0 = wing_env(t)
    fl1, sw1 = wing_env(t - 0.06)
    fl2, sw2 = wing_env(t - 0.12)
    fl3, sw3 = wing_env(t - 0.17)
    set_wing_symmetric(rots, fl0, sw0, 6.0 * rear, "wing_shoulder")
    set_wing_symmetric(rots, 0.60 * fl1, 0.55 * sw1, 0.0, "wing_elbow")
    set_wing_symmetric(rots, 0.50 * fl2, 0.45 * sw2, 0.0, "wing_wrist")
    set_wing_symmetric(rots, 0.45 * fl3, 0.35 * sw3, 0.0, "wing_tip")
    set_wing_symmetric(rots, 0.35 * fl3, 0.0, 0.0, "wing_claw")

    # Forelimbs lift threateningly off the ground during rear-up, then slam down!
    for side, sgn in (("l", -1.0), ("r", 1.0)):
        add_rot(
            rots,
            f"thigh_front_{side}",
            26.0 * crouch + 42.0 * rear + 24.0 * slam,
            sgn * 14.0 * rear,
            sgn * 14.0 * rear,
        )
        add_rot(rots, f"shin_front_{side}", -38.0 * crouch - 48.0 * rear - 34.0 * slam, 0.0, 0.0)
        add_rot(rots, f"foot_front_{side}", 16.0 * crouch - 24.0 * rear + 18.0 * slam, 0.0, 0.0)
        add_rot(rots, f"toe_front_{side}", 0.0 - 20.0 * rear, 0.0, 0.0)

        # Hind legs compress in crouch, drive powerfully straight in rear-up, absorb on slam.
        add_rot(rots, f"thigh_hind_{side}", 26.0 * crouch - 22.0 * rear + 18.0 * slam, 0.0, 0.0)
        add_rot(rots, f"shin_hind_{side}", -34.0 * crouch + 14.0 * rear - 24.0 * slam, 0.0, 0.0)
        add_rot(rots, f"foot_hind_{side}", 14.0 * crouch + 8.0 * rear + 10.0 * slam, 0.0, 0.0)

    # Tail curves gracefully upward just above the ground as counterbalance during rear-up (no floor clipping!).
    for i in range(8):
        lag = t - 0.045 * i
        r_l = bell(lag, 0.36, 0.92, 1.65)
        s_l = bell(lag, 1.45, 1.74, 2.20)
        add_rot(
            rots,
            f"tail_{i}",
            -(3.2 + 0.6 * i) * r_l - (4.0 + 0.8 * i) * s_l,
            (8.0 + 2.0 * i) * math.sin(2.0 * math.pi * lag / 1.4) * (0.4 + 0.6 * r_l),
            0.0,
        )

    return pelvis_loc, rots


def eval_wyvern_double_claw_swipe(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    # 0.00-0.42s wind-up right; 0.42-0.92s R-claw rake left; 0.92-1.50s L-claw cross-cleave right; 1.50-2.00s recover.
    wind_r = bell(t, 0.00, 0.32, 0.56)
    slash_r = bell(t, 0.36, 0.64, 1.00)
    slash_l = bell(t, 0.86, 1.18, 1.62)
    settle = bell(t, 1.48, 1.72, 2.00)

    # Forward combat lunge + weight shift.
    lunge_fwd = -0.45 * smoothstep(0.35, 1.25, t) * (1.0 - smoothstep(1.50, 2.00, t))
    lat = +0.18 * wind_r - 0.14 * slash_r + 0.16 * slash_l
    pelvis_y = -0.16 * wind_r + 0.08 * slash_r + 0.06 * slash_l - 0.14 * settle
    pelvis_loc = (lat, pelvis_y, lunge_fwd)

    # Full-body torso coil & counter-twist! (+ry = turn LEFT, -ry = turn RIGHT)
    twist = -18.0 * wind_r + 28.0 * slash_r - 30.0 * slash_l
    add_rot(rots, "pelvis", -4.0 * wind_r + 10.0 * slash_r + 10.0 * slash_l, 0.30 * twist, -6.0 * wind_r + 8.0 * slash_r - 8.0 * slash_l)
    add_rot(rots, "spine_0", 5.0 * (slash_r + slash_l), 0.25 * twist, 0.0)
    add_rot(rots, "spine_1", 6.0 * (slash_r + slash_l), 0.30 * twist, 0.0)
    add_rot(rots, "spine_2", 5.0 * (slash_r + slash_l), 0.32 * twist, 0.0)
    add_rot(rots, "chest", -6.0 * wind_r + 8.0 * (slash_r + slash_l), 0.42 * twist, -8.0 * slash_r + 8.0 * slash_l)

    # Snarling head tracking the target.
    add_rot(rots, "neck_0", -4.0 + 6.0 * (slash_r + slash_l), -0.35 * twist, 0.0)
    add_rot(rots, "neck_1", 4.0 * (slash_r + slash_l), -0.30 * twist, 0.0)
    add_rot(rots, "head", 6.0 * (slash_r + slash_l), -0.25 * twist, 6.0 * slash_r - 6.0 * slash_l)
    add_rot(rots, "jaw", -8.0 - 26.0 * max(slash_r, slash_l), 0.0, 0.0)

    # Right forelimb: coils high/wide on wind_r, then rakes violently across forward-left on slash_r!
    r_lift = 42.0 * wind_r + 58.0 * slash_r + 12.0 * settle
    r_sweep_y = -24.0 * wind_r + 36.0 * slash_r
    add_rot(rots, "thigh_front_r", r_lift, r_sweep_y, 18.0 * wind_r - 12.0 * slash_r)
    add_rot(rots, "shin_front_r", -54.0 * wind_r - 16.0 * slash_r - 18.0 * settle, 0.0, 0.0)
    add_rot(rots, "foot_front_r", -18.0 * wind_r - 24.0 * slash_r + 12.0 * settle, 0.0, 0.0)

    # Left forelimb: plants firmly during right slash, then erupts in wide cross-cleave on slash_l!
    l_lift = 14.0 * wind_r + 60.0 * slash_l + 14.0 * settle
    l_sweep_y = 22.0 * slash_r - 38.0 * slash_l
    add_rot(rots, "thigh_front_l", l_lift, l_sweep_y, -14.0 * slash_l)
    add_rot(rots, "shin_front_l", -18.0 * wind_r - 18.0 * slash_l - 20.0 * settle, 0.0, 0.0)
    add_rot(rots, "foot_front_l", 10.0 * wind_r - 26.0 * slash_l + 12.0 * settle, 0.0, 0.0)

    # Hind legs anchor & drive forward.
    add_rot(rots, "thigh_hind_l", 18.0 * wind_r - 14.0 * slash_r + 22.0 * slash_l + 12.0 * settle, 0.0, 0.0)
    add_rot(rots, "shin_hind_l", -22.0 * wind_r + 10.0 * slash_r - 26.0 * slash_l - 14.0 * settle, 0.0, 0.0)
    add_rot(rots, "thigh_hind_r", 14.0 * wind_r + 20.0 * slash_r - 14.0 * slash_l + 12.0 * settle, 0.0, 0.0)
    add_rot(rots, "shin_hind_r", -18.0 * wind_r - 24.0 * slash_r + 10.0 * slash_l - 14.0 * settle, 0.0, 0.0)

    # Wings counter-flare asymmetrically for fierce balance!
    l_wing_up = 26.0 * slash_r - 10.0 * slash_l + 14.0 * wind_r
    r_wing_up = -8.0 * slash_r + 30.0 * slash_l + 18.0 * wind_r
    add_rot(rots, "wing_shoulder_l", 0.0, -(18.0 * slash_r - 12.0 * slash_l), -l_wing_up)
    add_rot(rots, "wing_elbow_l", 0.0, -10.0 * slash_r, -0.75 * l_wing_up)
    add_rot(rots, "wing_wrist_l", 0.0, -6.0 * slash_r, -0.60 * l_wing_up)
    add_rot(rots, "wing_shoulder_r", 0.0, +(18.0 * slash_l - 12.0 * slash_r), +r_wing_up)
    add_rot(rots, "wing_elbow_r", 0.0, +10.0 * slash_l, +0.75 * r_wing_up)
    add_rot(rots, "wing_wrist_r", 0.0, +6.0 * slash_l, +0.60 * r_wing_up)

    # Massive tail whip counter-balancing the cross-cleave!
    for i in range(8):
        lag = t - 0.04 * i
        t_twist = -18.0 * bell(lag, 0.0, 0.32, 0.56) + 28.0 * bell(lag, 0.36, 0.64, 1.00) - 34.0 * bell(lag, 0.86, 1.18, 1.68)
        add_rot(rots, f"tail_{i}", -4.0 - 2.0 * math.sin(lag * 5.0), -0.52 * t_twist * (1.0 + 0.12 * i), 0.0)

    return pelvis_loc, rots


def eval_wyvern_wing_pounce_leap(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    # 0.00-0.52s deep crouched coil (wings HIGH!)
    # 0.52-1.56s parabolic airborne pounce + massive wing power-stroke!
    # 1.56-2.20s heavy absorbing landing crouch & rise.
    coil = bell(t, 0.00, 0.40, 0.64)
    land_crouch = bell(t, 1.50, 1.74, 2.20)

    # Airborne parabolic arc on [0.52, 1.56]
    t0_air, t1_air = 0.52, 1.56
    if t0_air <= t <= t1_air:
        u_air = (t - t0_air) / (t1_air - t0_air)  # 0..1
        parabola = 4.0 * u_air * (1.0 - u_air)    # 0 -> 1 -> 0
        air_env = math.sin(math.pi * u_air)
    else:
        u_air = 0.0 if t < t0_air else 1.0
        parabola = 0.0
        air_env = 0.0

    # Pelvis trajectory: coil back/down -> soar +1.35m high & lunge -2.8m forward -> slam crouch!
    pelvis_y = -0.38 * coil + 1.38 * parabola - 0.34 * land_crouch
    pelvis_z = +0.24 * coil - 2.85 * smootherstep(t0_air, t1_air, t)
    pelvis_loc = (0.0, pelvis_y, pelvis_z)

    # Pitch arc: nose rises sharply on launch, levels at apex, dives aggressively toward prey on descent!
    pitch_air = 20.0 * math.sin(2.0 * math.pi * u_air) * air_env if air_env > 0.0 else 0.0
    pelvis_pitch = -6.0 * coil + pitch_air - 7.0 * land_crouch
    add_rot(rots, "pelvis", pelvis_pitch, 0.0, 0.0)

    spine_arch = -3.0 * coil + 7.5 * math.sin(math.pi * u_air) * (1.0 - 1.4 * u_air) - 3.0 * land_crouch
    add_rot(rots, "spine_0", spine_arch, 0.0, 0.0)
    add_rot(rots, "spine_1", spine_arch * 1.05, 0.0, 0.0)
    add_rot(rots, "spine_2", spine_arch * 1.05, 0.0, 0.0)
    add_rot(rots, "chest", -3.0 * coil + 9.0 * bell(t, 0.50, 0.80, 1.25) - 6.0 * bell(t, 1.15, 1.48, 1.78), 0.0, 0.0)

    # Head locked fiercely onto target throughout coil, airborne leap, AND landing absorption!
    add_rot(rots, "neck_0", 9.0 * coil - 5.0 * bell(t, 0.55, 0.85, 1.20) + 10.0 * bell(t, 1.15, 1.48, 1.75) + 6.0 * land_crouch, 0.0, 0.0)
    add_rot(rots, "neck_1", 10.0 * coil + 8.0 * bell(t, 1.10, 1.48, 1.80) + 8.0 * land_crouch, 0.0, 0.0)
    add_rot(rots, "neck_2", 8.0 * coil + 6.0 * bell(t, 1.10, 1.48, 1.80) + 8.0 * land_crouch, 0.0, 0.0)
    add_rot(rots, "head", 10.0 * coil + 6.0 * air_env + 8.0 * land_crouch, 0.0, 0.0)
    add_rot(rots, "jaw", -10.0 * coil - 36.0 * bell(t, 0.72, 1.25, 1.66) - 16.0 * land_crouch, 0.0, 0.0)

    # MASSIVE Wing Power-Stroke Cycle with realistic aerodynamic cupping & tip phase lag!
    # Coil (0..0.48): draw wings HIGH (+42 deg)
    # Power downstroke (0.48..0.88): sweeping downward beat (-34 deg shoulder, cupping air cleanly)
    # Mid-air recovery & braking flare (0.88..1.55): lift back to +32 deg & flare forward
    # Landing billow (1.55..2.20): rebound up slightly then fold smoothly to rest.
    wing_flap_keys = [
        (0.00, 0.0),
        (0.42, 42.0),
        (0.56, 34.0),
        (0.84, -34.0),
        (1.18, 32.0),
        (1.48, 16.0),
        (1.74, 24.0),
        (2.00, 4.0),
        (2.20, 0.0),
    ]
    wing_sweep_keys = [
        (0.00, 0.0),
        (0.42, -10.0),
        (0.84, 26.0),
        (1.18, -10.0),
        (1.48, 24.0),
        (1.74, 8.0),
        (2.20, 0.0),
    ]

    fl0 = hermite_keys(t, wing_flap_keys)
    sw0 = hermite_keys(t, wing_sweep_keys)
    fl1 = hermite_keys(t - 0.06, wing_flap_keys)
    sw1 = hermite_keys(t - 0.06, wing_sweep_keys)
    fl2 = hermite_keys(t - 0.12, wing_flap_keys)
    sw2 = hermite_keys(t - 0.12, wing_sweep_keys)
    fl3 = hermite_keys(t - 0.17, wing_flap_keys)

    # Aerodynamic wingbeat: shoulder drives the big sweep; outer joints cup smoothly without folding under the belly.
    set_wing_symmetric(rots, fl0, sw0, 8.0 * air_env, "wing_shoulder")
    set_wing_symmetric(rots, 0.48 * fl1, 0.50 * sw1, 0.0, "wing_elbow")
    set_wing_symmetric(rots, 0.38 * fl2, 0.38 * sw2, 0.0, "wing_wrist")
    set_wing_symmetric(rots, 0.32 * fl3, 0.25 * sw2, 0.0, "wing_tip")
    set_wing_symmetric(rots, 0.25 * fl3, 0.0, 0.0, "wing_claw")

    # Forelimbs: deeply crouched -> tucked on launch -> reaching aggressively forward to strike -> heavy landing crouch!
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
        add_rot(
            rots,
            f"shin_front_{side}",
            -54.0 * coil - 58.0 * tuck_launch - 10.0 * reach_strike - 48.0 * land_crouch,
            0.0,
            0.0,
        )
        add_rot(
            rots,
            f"foot_front_{side}",
            22.0 * coil - 20.0 * tuck_launch - 24.0 * reach_strike + 22.0 * land_crouch,
            0.0,
            0.0,
        )

        # Hind legs: deeply coiled -> kick straight back on launch -> swing forward to land -> deep landing absorption!
        kick_back = bell(t, 0.50, 0.88, 1.32)
        prep_land = bell(t, 1.18, 1.48, 1.72)
        add_rot(
            rots,
            f"thigh_hind_{side}",
            38.0 * coil - 42.0 * kick_back + 32.0 * prep_land + 34.0 * land_crouch,
            0.0,
            0.0,
        )
        add_rot(
            rots,
            f"shin_hind_{side}",
            -52.0 * coil + 24.0 * kick_back - 26.0 * prep_land - 46.0 * land_crouch,
            0.0,
            0.0,
        )
        add_rot(
            rots,
            f"foot_hind_{side}",
            20.0 * coil - 18.0 * kick_back + 14.0 * prep_land + 18.0 * land_crouch,
            0.0,
            0.0,
        )

    # Tail streams behind in aerodynamic whip!
    for i in range(8):
        lag = t - 0.045 * i
        a_l = bell(lag, 0.50, 1.04, 1.62)
        l_l = bell(lag, 1.48, 1.78, 2.20)
        add_rot(
            rots,
            f"tail_{i}",
            -5.0 * coil + (-9.0 - 1.2 * i) * a_l + (-10.0 - 1.5 * i) * l_l,
            (9.0 + 2.0 * i) * math.sin(2.0 * math.pi * lag / 1.1) * (0.2 + 0.8 * a_l),
            0.0,
        )

    return pelvis_loc, rots


def eval_wyvern_stagger_recoil(t: float, dur: float) -> Tuple[Tuple[float, float, float], Dict[str, List[float]]]:
    rots: Dict[str, List[float]] = {}

    # 0.00-0.46s violent parry impact snap-back; 0.46-1.15s dazed stumble; 1.15-1.80s furious recovery.
    impact = bell(t, 0.00, 0.24, 0.72)
    stumble = bell(t, 0.36, 0.82, 1.38)
    recover = bell(t, 1.15, 1.48, 1.80)

    pelvis_loc = (
        +0.14 * impact - 0.08 * stumble,
        -0.14 * impact - 0.22 * stumble - 0.08 * recover,
        +0.38 * smoothstep(0.0, 0.36, t) * (1.0 - 0.5 * smoothstep(1.10, 1.80, t)),
    )

    add_rot(rots, "pelvis", 14.0 * impact - 6.0 * stumble, -14.0 * impact + 8.0 * stumble, -14.0 * impact + 8.0 * stumble)
    add_rot(rots, "spine_0", 10.0 * impact - 6.0 * recover, -8.0 * impact, -6.0 * impact)
    add_rot(rots, "spine_1", 12.0 * impact - 5.0 * recover, -10.0 * impact + 6.0 * stumble, 0.0)
    add_rot(rots, "spine_2", 12.0 * impact, -10.0 * impact + 8.0 * stumble, 0.0)
    add_rot(rots, "chest", 14.0 * impact - 8.0 * recover, -12.0 * impact + 10.0 * stumble, -10.0 * impact + 8.0 * stumble)

    # Violent head/neck snap-back + dazed head shake!
    shake = math.sin(2.0 * math.pi * 3.8 * t) * stumble
    add_rot(rots, "neck_0", 16.0 * impact - 8.0 * recover, -14.0 * impact + 14.0 * shake, 0.0)
    add_rot(rots, "neck_1", 16.0 * impact - 6.0 * recover, -12.0 * impact + 16.0 * shake, 6.0 * shake)
    add_rot(rots, "neck_2", 14.0 * impact, -10.0 * impact + 14.0 * shake, -6.0 * shake)
    add_rot(rots, "head", 18.0 * impact - 6.0 * recover, -10.0 * impact + 16.0 * shake, -10.0 * impact + 8.0 * shake)
    add_rot(rots, "jaw", -38.0 * impact - 16.0 * stumble - 10.0 * recover, 0.0, 0.0)

    # Front-left leg buckles sharply; front-right scrambles to brace.
    add_rot(rots, "thigh_front_l", 34.0 * impact + 28.0 * stumble + 10.0 * recover, -14.0 * impact, -16.0 * impact)
    add_rot(rots, "shin_front_l", -58.0 * impact - 44.0 * stumble - 14.0 * recover, 0.0, 0.0)
    add_rot(rots, "foot_front_l", -14.0 * impact + 16.0 * stumble, 0.0, 0.0)

    add_rot(rots, "thigh_front_r", 16.0 * impact + 22.0 * stumble, 12.0 * impact, 10.0 * impact)
    add_rot(rots, "shin_front_r", -26.0 * impact - 30.0 * stumble, 0.0, 0.0)
    add_rot(rots, "foot_front_r", 14.0 * impact + 14.0 * stumble, 0.0, 0.0)

    for side in ("l", "r"):
        add_rot(rots, f"thigh_hind_{side}", 16.0 * impact + 22.0 * stumble + 10.0 * recover, 0.0, 0.0)
        add_rot(rots, f"shin_hind_{side}", -22.0 * impact - 28.0 * stumble - 12.0 * recover, 0.0, 0.0)

    # Asymmetrical wild wing balance flare with lag!
    def w_l(te: float) -> Tuple[float, float]:
        im = bell(te, 0.0, 0.28, 0.80)
        st = bell(te, 0.48, 0.90, 1.48)
        return 42.0 * im - 14.0 * st, -24.0 * im + 22.0 * st

    def w_r(te: float) -> Tuple[float, float]:
        im = bell(te, 0.0, 0.24, 0.76)
        st = bell(te, 0.42, 0.86, 1.44)
        return 26.0 * im + 28.0 * st, 22.0 * im - 16.0 * st

    for idx, jn in enumerate(("wing_shoulder", "wing_elbow", "wing_wrist", "wing_tip")):
        lag = 0.055 * idx
        scale = [1.0, 0.72, 0.58, 0.48][idx]
        fl_l, sw_l = w_l(t - lag)
        fl_r, sw_r = w_r(t - lag)
        add_rot(rots, f"{jn}_l", 0.0, -sw_l * scale, -fl_l * scale)
        add_rot(rots, f"{jn}_r", 0.0, +sw_r * scale, +fl_r * scale)

    # Tail lashes sharply for balance.
    for i in range(8):
        lag = t - 0.04 * i
        im = bell(lag, 0.0, 0.28, 0.85)
        st = bell(lag, 0.45, 0.92, 1.55)
        add_rot(rots, f"tail_{i}", (-8.0 - 1.5 * i) * im + 5.0 * st, -(12.0 + 2.2 * i) * im + (10.0 + 1.8 * i) * st, 0.0)

    return pelvis_loc, rots


WYVERN_CLIPS = [
    ("Wyvern_Prowl_Idle", 2.4, eval_wyvern_prowl_idle),
    ("Wyvern_Stalk_Walk", 1.6, eval_wyvern_stalk_walk),
    ("Wyvern_Roar_WingFlare", 2.2, eval_wyvern_roar_wingflare),
    ("Wyvern_DoubleClaw_Swipe", 2.0, eval_wyvern_double_claw_swipe),
    ("Wyvern_WingPounce_Leap", 2.2, eval_wyvern_wing_pounce_leap),
    ("Wyvern_Stagger_Recoil", 1.8, eval_wyvern_stagger_recoil),
]


def author_wyvern_mocap():
    print("\n=== Deliverable 2: Authoring 6 Organic Biomechanical Wyvern Clips ===")
    clear_scene()
    bpy.ops.import_scene.gltf(filepath=str(WYVERN_RIGGED))
    arm = next(o for o in bpy.data.objects if o.type == "ARMATURE")
    arm.name = "abyssal_wyvern_skin"

    for pb in arm.pose.bones:
        pb.rotation_mode = "QUATERNION"

    valid_bones = set(arm.pose.bones.keys())
    authored_actions: List[bpy.types.Action] = []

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

        # Apply each frame's pose to measure exact paw/tail floor clearance and lift
        # pelvis_y cleanly whenever a paw would dip below Z=0.055m (zero floor sinking!).
        for ploc, rots in frame_evals:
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

        act = bpy.data.actions.new(name=clip_name)
        act.use_fake_user = True
        cb = get_action_fcurve_bag(act, arm)
        write_fcurve_samples(cb, 'pose.bones["pelvis"].location', 3, frames, pelvis_locs)
        for bn in sorted_bones:
            write_fcurve_samples(cb, f'pose.bones["{bn}"].rotation_quaternion', 4, frames, bone_quats[bn])
        authored_actions.append(act)
        print(
            f"  Authored {clip_name:<26} frames={len(frames):<3} dur={dur_s:.2f}s "
            f"animated_bones={len(sorted_bones)}"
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


def main():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    only = argv[0] if argv else "all"
    if only in ("all", "warrior"):
        retarget_warrior_mocap()
    if only in ("all", "wyvern"):
        author_wyvern_mocap()
    print("\nW8-2A retarget_ual_mocap.py finished cleanly!")


if __name__ == "__main__":
    main()
