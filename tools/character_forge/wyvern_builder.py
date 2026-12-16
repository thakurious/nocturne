"""Abyssal Stag-Wyvern boss creature builder (Blender 5.3)."""

import math
import bpy
from mathutils import Vector

import anatomy_grammar as ag

TAU = math.pi * 2.0


def V(x, y, z):
    return Vector((x, y, z))


def _rigid(bone):
    return {'mode': 'rigid', 'bone': bone}


def _smooth(bones, power=2.8, smooth=2):
    return {'mode': 'smooth', 'bones': list(bones), 'power': power, 'smooth': smooth}


def _shell(name, data, mat, weight, bone_segs, subsurf=0, solidify=None, bevel=None, smooth_iters=2,
           shade_smooth=True):
    obj = ag.obj_from_loft(name, data, mat=mat)
    ag.finish_shell(obj, subsurf=subsurf, solidify=solidify, bevel=bevel)
    if not shade_smooth:
        for poly in obj.data.polygons:
            poly.use_smooth = False
    ag.assign_weights(obj, weight, bone_segs, smooth_iters=smooth_iters)
    if weight.get('mode') == 'rigid':
        bone = weight['bone']
        vg_names = {g.index: g.name for g in obj.vertex_groups}
        for v in obj.data.vertices:
            ws = [(vg_names.get(g.group), g.weight) for g in v.groups if g.weight > 1e-7]
            assert len(ws) == 1 and ws[0][0] == bone and abs(ws[0][1] - 1.0) < 1e-6, \
                f'rigid shell {name} vertex {v.index} has weights {ws} (expected 1.0 {bone})'
    return obj


def _mirror_shell(obj, new_name):
    """Create an X-mirrored finalized shell with remapped right-side bone groups."""
    mesh = obj.data.copy()
    mesh.name = new_name + '_mesh'
    for v in mesh.vertices:
        v.co.x = -v.co.x
    mesh.flip_normals()
    new_obj = bpy.data.objects.new(new_name, mesh)
    bpy.context.scene.collection.objects.link(new_obj)
    new_obj.vertex_groups.clear()
    vgmap = {}
    for vg in obj.vertex_groups:
        nm = vg.name[:-2] + '_r' if vg.name.endswith('_l') else vg.name
        vgmap[vg.index] = new_obj.vertex_groups.new(name=nm)
    for v_src, v_dst in zip(obj.data.vertices, mesh.vertices):
        for ge in v_src.groups:
            if ge.weight > 1e-7:
                vgmap[ge.group].add([v_dst.index], ge.weight, 'REPLACE')
    return new_obj


# ---------------------------------------------------------------- anatomy control data


TORSO_CTRL = [
    # (y, z_center, ra_vertical, rb_lateral)
    (1.12, 1.97, 0.27, 0.31),
    (0.92, 1.96, 0.31, 0.37),
    (0.64, 1.93, 0.27, 0.33),
    (0.34, 1.90, 0.22, 0.27),
    (0.04, 1.92, 0.25, 0.31),
    (-0.22, 1.95, 0.33, 0.40),
    (-0.52, 1.99, 0.385, 0.49),
    (-0.82, 2.01, 0.37, 0.49),
    (-1.06, 2.05, 0.32, 0.43),
    (-1.26, 2.11, 0.26, 0.28),
]

NECK_CTRL = [
    (0.0, -1.16, 2.06), (0.0, -1.34, 2.28), (0.0, -1.56, 2.50),
    (0.0, -1.80, 2.70), (0.0, -2.02, 2.82),
]

HEAD_CTRL = [
    (0.0, -1.98, 2.82), (0.0, -2.14, 2.86), (0.0, -2.36, 2.80),
    (0.0, -2.58, 2.72), (0.0, -2.76, 2.65), (0.0, -2.85, 2.61),
]

JAW_CTRL = [
    (0.0, -2.08, 2.64), (0.0, -2.26, 2.52), (0.0, -2.46, 2.43),
    (0.0, -2.64, 2.37), (0.0, -2.78, 2.34),
]

TAIL_CTRL = [
    (0.0, 1.04, 1.97), (0.0, 1.44, 1.88), (0.0, 1.82, 1.74), (0.0, 2.18, 1.60),
    (0.0, 2.54, 1.54), (0.0, 2.88, 1.62), (0.0, 3.20, 1.80), (0.0, 3.48, 1.98),
    (0.0, 3.70, 2.12), (0.0, 3.84, 2.20),
]

TAIL_RADII = [0.27, 0.245, 0.215, 0.18, 0.15, 0.122, 0.098, 0.076, 0.056, 0.038, 0.022, 0.012]

WING_WRIST = V(1.78, -0.78, 3.18)
WING_HUB = V(2.04, -0.80, 3.20)

SPAR_CTRL = {
    1: [(2.04, -0.80, 3.20), (2.44, -0.94, 3.15), (2.84, -1.10, 3.06), (3.20, -1.25, 2.95)],
    2: [(2.04, -0.80, 3.20), (2.42, -0.70, 3.04), (2.82, -0.56, 2.85), (3.18, -0.42, 2.62)],
    3: [(2.04, -0.80, 3.20), (2.40, -0.42, 2.98), (2.66, -0.06, 2.78), (2.88, 0.28, 2.55)],
    4: [(2.04, -0.80, 3.20), (2.32, -0.42, 3.02), (2.36, 0.26, 2.94), (2.32, 0.94, 2.72)],
}

FRONT_LEG = {
    'shoulder': V(0.54, -1.02, 2.02),
    'elbow': V(0.59, -1.44, 1.42),
    'carpus': V(0.57, -1.00, 0.84),
    'ball': V(0.57, -1.30, 0.16),
    'toe': V(0.57, -1.50, 0.06),
    'toe_tip': V(0.57, -1.74, 0.045),
}

REAR_LEG = {
    'hip': V(0.53, 0.86, 1.94),
    'hip_root': V(0.34, 0.88, 2.04),
    'knee': V(0.61, 0.36, 1.38),
    'hock': V(0.59, 1.08, 0.84),
    'ball': V(0.59, 0.66, 0.16),
    'toe': V(0.59, 0.46, 0.06),
    'toe_tip': V(0.59, 0.22, 0.045),
}

ANTLER_BEAM = [(0.17, -2.10, 3.00), (0.34, -2.08, 3.17), (0.48, -1.88, 3.30),
               (0.58, -1.56, 3.37), (0.64, -1.22, 3.35), (0.68, -0.96, 3.24)]
ANTLER_TINES = {
    1: [(0.30, -2.02, 3.12), (0.48, -2.18, 3.25), (0.64, -2.10, 3.34)],
    2: [(0.47, -1.84, 3.28), (0.70, -1.76, 3.35), (0.88, -1.56, 3.31)],
    3: [(0.56, -1.54, 3.35), (0.68, -1.38, 3.39), (0.80, -1.20, 3.35)],
    4: [(0.22, -2.14, 3.02), (0.28, -2.30, 3.15), (0.36, -2.36, 3.26)],
    5: [(0.62, -1.20, 3.34), (0.72, -1.10, 3.38), (0.84, -0.98, 3.33)],
    6: [(0.24, -2.06, 3.05), (0.34, -2.22, 3.13), (0.46, -2.30, 3.20)],
}

DORSAL_PLATES = [
    # (y, z_top, anchor bone, scale)
    (-0.98, 2.44, 'spine_04', 1.72),
    (-0.74, 2.47, 'spine_04', 1.92),
    (-0.48, 2.45, 'spine_03', 1.78),
    (-0.22, 2.40, 'spine_03', 1.60),
    (0.04, 2.34, 'spine_02', 1.46),
    (0.30, 2.29, 'spine_02', 1.36),
    (0.56, 2.26, 'spine_01', 1.26),
    (0.82, 2.27, 'pelvis', 1.16),
    (1.06, 2.22, 'pelvis', 1.00),
]

MANE_SPIKES = [
    (-1.34, 2.38, 'mane_01', 0.94),
    (-1.56, 2.54, 'mane_02', 1.04),
    (-1.78, 2.68, 'mane_03', 1.08),
    (-1.97, 2.80, 'mane_04', 0.98),
]

TAIL_FINS = [
    (1.56, 2.03, 'tail_02', 1.04),
    (1.94, 1.90, 'tail_03', 0.98),
    (2.32, 1.78, 'tail_04', 0.92),
    (2.68, 1.72, 'tail_05', 0.86),
    (3.00, 1.78, 'tail_06', 0.80),
    (3.26, 1.90, 'tail_fin_01', 0.88),
    (3.50, 2.05, 'tail_fin_02', 0.82),
    (3.70, 2.17, 'tail_07', 0.66),
]


def _interp_ctrl(ctrl, y):
    """Interpolate torso (y, zc, ra, rb) list at coordinate y (ctrl sorted descending in y)."""
    pts = sorted(ctrl, key=lambda c: c[0])
    if y <= pts[0][0]:
        return pts[0][1], pts[0][2], pts[0][3]
    if y >= pts[-1][0]:
        return pts[-1][1], pts[-1][2], pts[-1][3]
    for i in range(len(pts) - 1):
        y0, y1 = pts[i][0], pts[i + 1][0]
        if y0 <= y <= y1:
            t = (y - y0) / (y1 - y0)
            return (pts[i][1] * (1 - t) + pts[i + 1][1] * t,
                    pts[i][2] * (1 - t) + pts[i + 1][2] * t,
                    pts[i][3] * (1 - t) + pts[i + 1][3] * t)
    return pts[-1][1], pts[-1][2], pts[-1][3]


def build_skeleton_specs():
    bones = []

    def add(name, head, tail, parent=None):
        bones.append({'name': name, 'head': tuple(head), 'tail': tuple(tail), 'parent': parent})

    # Spine core
    add('pelvis', (0, 1.06, 1.96), (0, 0.74, 1.94))
    add('spine_01', (0, 0.74, 1.94), (0, 0.40, 1.92), 'pelvis')
    add('spine_02', (0, 0.40, 1.92), (0, 0.04, 1.93), 'spine_01')
    add('spine_03', (0, 0.04, 1.93), (0, -0.34, 1.96), 'spine_02')
    add('spine_04', (0, -0.34, 1.96), (0, -0.92, 2.04), 'spine_03')
    add('neck_01', (0, -1.08, 2.08), (0, -1.40, 2.34), 'spine_04')
    add('neck_02', (0, -1.40, 2.34), (0, -1.72, 2.60), 'neck_01')
    add('neck_03', (0, -1.72, 2.60), (0, -2.02, 2.83), 'neck_02')
    add('head', (0, -2.02, 2.83), (0, -2.62, 2.68), 'neck_03')
    add('jaw', (0, -2.12, 2.62), (0, -2.78, 2.35), 'head')

    for s, suffix in ((1.0, 'l'), (-1.0, 'r')):
        def m(p):
            return (p.x * s, p.y, p.z)
        # Front legs
        fl = FRONT_LEG
        add(f'f_scapula_{suffix}', m(V(0.34, -0.86, 2.24)), m(fl['shoulder']), 'spine_04')
        add(f'f_upper_{suffix}', m(fl['shoulder']), m(fl['elbow']), f'f_scapula_{suffix}')
        add(f'f_lower_{suffix}', m(fl['elbow']), m(fl['carpus']), f'f_upper_{suffix}')
        add(f'f_metacarpal_{suffix}', m(fl['carpus']), m(fl['ball']), f'f_lower_{suffix}')
        add(f'f_paw_{suffix}', m(fl['ball']), m(fl['toe']), f'f_metacarpal_{suffix}')
        add(f'f_toe_{suffix}', m(fl['toe']), m(fl['toe_tip']), f'f_paw_{suffix}')
        # Rear legs
        rl = REAR_LEG
        add(f'r_hip_{suffix}', m(rl['hip_root']), m(rl['hip']), 'pelvis')
        add(f'r_thigh_{suffix}', m(rl['hip']), m(rl['knee']), f'r_hip_{suffix}')
        add(f'r_shin_{suffix}', m(rl['knee']), m(rl['hock']), f'r_thigh_{suffix}')
        add(f'r_hock_{suffix}', m(rl['hock']), m(rl['ball']), f'r_shin_{suffix}')
        add(f'r_paw_{suffix}', m(rl['ball']), m(rl['toe']), f'r_hock_{suffix}')
        add(f'r_toe_{suffix}', m(rl['toe']), m(rl['toe_tip']), f'r_paw_{suffix}')
        # Wings
        add(f'wing_shoulder_{suffix}', m(V(0.30, -0.70, 2.32)), m(V(0.96, -0.50, 2.98)), 'spine_04')
        add(f'wing_elbow_{suffix}', m(V(0.96, -0.50, 2.98)), m(WING_WRIST * V(s, 1, 1)), f'wing_shoulder_{suffix}')
        add(f'wing_wrist_{suffix}', m(WING_WRIST), m(WING_HUB * V(s, 1, 1)), f'wing_elbow_{suffix}')
        for fi in range(1, 5):
            ctrl = SPAR_CTRL[fi]
            tip = V(ctrl[-1][0], ctrl[-1][1], ctrl[-1][2])
            add(f'wing_finger_{fi}_{suffix}', m(WING_HUB), m(tip), f'wing_wrist_{suffix}')
        # Antler crown bones
        add(f'antler_{suffix}_01', m(V(*ANTLER_BEAM[0])), m(V(*ANTLER_BEAM[2])), 'head')
        add(f'antler_{suffix}_02', m(V(*ANTLER_BEAM[2])), m(V(*ANTLER_BEAM[3])), f'antler_{suffix}_01')
        add(f'antler_{suffix}_03', m(V(*ANTLER_BEAM[3])), m(V(*ANTLER_BEAM[5])), f'antler_{suffix}_02')
        add(f'brow_horn_{suffix}', m(V(0.20, -2.18, 2.88)), m(V(0.34, -1.88, 2.93)), 'head')

    # 8-bone whip tail
    tail_pts = ag.sample_path([V(*c) for c in TAIL_CTRL], 16)
    # 9 joint stations (head of each + final tail) spread along tail
    stations = [tail_pts[int(round(i * 15 / 8))] for i in range(9)]
    prev = 'pelvis'
    for t in range(8):
        add(f'tail_{t + 1:02d}', stations[t], stations[t + 1], prev)
        prev = f'tail_{t + 1:02d}'
    # Neck mane anchors & tail fin anchors
    for k, (y, z, bone, _s) in enumerate(MANE_SPIKES):
        kk = k + 1
        add(f'mane_{kk:02d}', (0, y - 0.03, z - 0.02), (0, y + 0.16, z + 0.10),
            'neck_01' if k < 3 else 'neck_02')
    add('tail_fin_01', (0, 3.26, 1.90), (0, 3.34, 2.22), 'tail_06')
    add('tail_fin_02', (0, 3.50, 2.05), (0, 3.58, 2.34), 'tail_07')
    return bones


# ---------------------------------------------------------------- body core


def _build_body(bones, segs):
    objs = []
    # ---- Torso (hunched muscular chest, lean waist, rib contours)
    path = ag.sample_path([V(0, c[0], c[1]) for c in TORSO_CTRL], 14)
    ra = ag.lerp_list([c[2] for c in TORSO_CTRL], 14)
    rb = ag.lerp_list([c[3] for c in TORSO_CTRL], 14)

    def torso_mod(th, u, i):
        chest = math.exp(-((u - 0.72) / 0.16) ** 2)
        waist = math.exp(-((u - 0.46) / 0.12) ** 2)
        ribzone = math.exp(-((u - 0.62) / 0.10) ** 2)
        dorsal = max(0.0, math.cos(th)) ** 10
        belly = max(0.0, -math.cos(th)) ** 8
        flank = math.exp(-((abs(th - math.pi) - math.pi / 2) / 0.95) ** 2)
        ribs = 0.022 * math.cos(13 * th) * ribzone * flank
        return (1.0 + 0.09 * dorsal * chest + 0.07 * belly * chest + 0.06 * flank * chest
                - 0.035 * flank * waist + ribs + 0.012 * ag.wobble(u, 4.1, 3.0))

    d = ag.ring_loft(path, ra, rb, segs=14, ref_up=(0, 0, 1), closed=True, cap_start=True,
                     cap_end=True, cap_bulge_start=0.04, cap_bulge_end=0.04, mod=torso_mod,
                     uv_repeat=(2.0, 2.5))
    objs.append(_shell('torso_hide', d, 'wy_hide',
                       _smooth(['pelvis', 'spine_01', 'spine_02', 'spine_03', 'spine_04',
                                'neck_01', 'r_hip_l', 'r_hip_r'], power=2.5, smooth=2),
                       segs, subsurf=1, smooth_iters=2))

    # ---- Neck
    npath = ag.sample_path([V(*c) for c in NECK_CTRL], 9)
    nra = ag.lerp_list([0.30, 0.27, 0.24, 0.215, 0.19], 9)
    nrb = ag.lerp_list([0.295, 0.262, 0.232, 0.208, 0.184], 9)

    def neck_mod(th, u, i):
        dorsal = max(0.0, math.cos(th)) ** 8
        throat = max(0.0, -math.cos(th)) ** 6
        side = abs(math.sin(th)) ** 3
        return 1.0 + 0.06 * dorsal + 0.04 * throat + 0.035 * side * math.sin(TAU * (u * 4.0 + th * 0.1)) \
            + 0.01 * ag.wobble(u, 1.7, 3.0)

    d = ag.ring_loft(npath, nra, nrb, segs=12, ref_up=(0, 0, 1), closed=True, cap_start=True,
                     cap_end=True, mod=neck_mod, uv_repeat=(1.8, 2.0))
    objs.append(_shell('neck_hide', d, 'wy_hide',
                       _smooth(['spine_04', 'neck_01', 'neck_02', 'neck_03', 'head'], power=2.6, smooth=2),
                       segs, subsurf=1, smooth_iters=2))

    # ---- Rib arches (sculpted visible rib contours on both flanks)
    for k, yy in enumerate((-0.60, -0.42, -0.24, -0.06)):
        zc, ra_t, rb_t = _interp_ctrl(TORSO_CTRL, yy)
        for side in (-1.0, 1.0):
            arc_pts = []
            th_a, th_b = 0.62, 1.78
            for q in range(8):
                th = th_a + (th_b - th_a) * q / 7.0
                # frame: a=+Z, b=-X for rear->front path; side=+1 (left) uses -b
                px = -side * rb_t * 1.015 * math.sin(th)
                pz = zc + ra_t * 1.015 * math.cos(th)
                arc_pts.append(V(px, yy + 0.03 * math.sin(math.pi * q / 7.0), pz))
            rr = [0.030] * 8
            rr[0] *= 0.35
            rr[-1] *= 0.35
            d = ag.ring_loft(arc_pts, rr, rr, segs=7, ref_up=(0, 1, 0), closed=True,
                             cap_start=True, cap_end=True, uv_repeat=(0.5, 1.0))
            objs.append(_shell(f'rib_{side:+.0f}_{k}', d, 'wy_hide',
                               _smooth(['spine_02', 'spine_03', 'spine_04'], power=2.8, smooth=2),
                               segs, subsurf=0, smooth_iters=1))

    # ---- Tail (8-segment whip tapering over 3.2 m)
    tpath = ag.sample_path([V(*c) for c in TAIL_CTRL], 16)
    tra = ag.lerp_list(TAIL_RADII, 16)
    trb = [r * 0.94 for r in tra]

    def tail_mod(th, u, i):
        dorsal = max(0.0, math.cos(th)) ** 8
        ventral = max(0.0, -math.cos(th)) ** 6
        tendon = 0.035 * math.cos(4 * th + u * 5.0)
        return 1.0 + 0.05 * dorsal * (1 - 0.5 * u) + 0.03 * ventral * (1 - 0.6 * u) + tendon * (1 - 0.6 * u) \
            + 0.012 * ag.wobble(u, 3.3, 4.0) * (1 - 0.5 * u)

    d = ag.ring_loft(tpath, tra, trb, segs=12, ref_up=(0, 0, 1), closed=True, cap_start=True,
                     cap_end=True, mod=tail_mod, uv_repeat=(1.6, 3.0))
    objs.append(_shell('tail_hide', d, 'wy_hide',
                       _smooth(['pelvis', 'tail_01', 'tail_02', 'tail_03', 'tail_04', 'tail_05',
                                'tail_06', 'tail_07', 'tail_08'], power=2.4, smooth=2),
                       segs, subsurf=1, smooth_iters=2))

    # ---- Forked obsidian bone-blade tail tip (2 curved blades, rigid tail_08)
    for bi, pts in enumerate((
        [(0.0, 3.74, 2.20), (0.0, 3.86, 2.29), (0.0, 3.96, 2.35), (0.0, 4.01, 2.33)],
        [(0.0, 3.74, 2.17), (0.0, 3.86, 2.09), (0.0, 3.95, 2.00), (0.0, 3.99, 1.93)],
    )):
        bpath = ag.sample_path([V(*p) for p in pts], 6)
        b_h = ag.lerp_list([0.075, 0.105, 0.120, 0.095, 0.052, 0.010], 6)  # blade height in YZ
        b_t = ag.lerp_list([0.028, 0.040, 0.044, 0.032, 0.018, 0.005], 6)  # lateral thickness X
        # path in YZ plane, ref_up=(1,0,0): a=X thickness, b=T x X (in-plane height)
        d = ag.ring_loft(bpath, b_t, b_h, segs=8, ref_up=(1, 0, 0), closed=True, cap_start=True,
                         cap_end=True, cap_bulge_start=0.012, cap_bulge_end=0.035,
                         mod=lambda th, u, i: 1.0 + 0.16 * math.cos(4 * th), uv_repeat=(0.8, 1.0))
        objs.append(_shell(f'tail_blade_{bi}', d, 'wy_obsidian', _rigid('tail_08'), segs,
                           subsurf=0, bevel=(0.0025, 1), shade_smooth=False))

    # ---- Tail dorsal fin spikes
    for fi, (y, ztop, bone, sc) in enumerate(TAIL_FINS):
        objs.append(_shard_plate(f'tail_fin_{fi}', y, ztop - 0.015, sc, 'wy_obsidian', _rigid(bone), segs))

    # ---- Dorsal obsidian spine plates (rigid 1.0 each to single anchor bone)
    for pi, (y, ztop, bone, sc) in enumerate(DORSAL_PLATES):
        objs.append(_shard_plate(f'dorsal_plate_{pi}', y, ztop - 0.02, sc, 'wy_obsidian', _rigid(bone), segs))
    for mi, (y, ztop, bone, sc) in enumerate(MANE_SPIKES):
        objs.append(_shard_plate(f'mane_spike_{mi}', y, ztop - 0.02, sc, 'wy_obsidian', _rigid(bone), segs))
    return objs


def _shard_plate(name, y, z0, sc, mat, weight, segs):
    """Faceted obsidian dorsal fin/shard sweeping backward along the spine."""
    path = [V(0, y - 0.105 * sc, z0 + 0.005 * sc), V(0, y - 0.025 * sc, z0 + 0.085 * sc),
            V(0, y + 0.060 * sc, z0 + 0.125 * sc), V(0, y + 0.155 * sc, z0 + 0.080 * sc),
            V(0, y + 0.225 * sc, z0 + 0.012 * sc)]
    ra = [r * sc for r in (0.026, 0.066, 0.090, 0.060, 0.008)]
    rb = [r * sc for r in (0.014, 0.024, 0.030, 0.020, 0.005)]

    def mod(th, u, i):
        return 1.0 + 0.22 * max(0.0, math.cos(th)) ** 4 + 0.06 * math.cos(2 * th)

    d = ag.ring_loft(path, ra, rb, segs=6, ref_up=(0, 0, 1), closed=True, cap_start=True,
                     cap_end=True, cap_bulge_start=0.008, cap_bulge_end=0.035 * sc, mod=mod,
                     uv_repeat=(0.7, 1.0))
    obj = ag.obj_from_loft(name, d, mat=mat)
    ag.finish_shell(obj, subsurf=0, solidify=None, bevel=None)
    for poly in obj.data.polygons:
        poly.use_smooth = False
    ag.assign_weights(obj, weight, SEGS, smooth_iters=0)
    return obj


# ---------------------------------------------------------------- head, jaw, teeth, antlers


def _build_head(bones, segs):
    objs = []
    # ---- Cranium / upper skull (angular draconic-lupine skull)
    path = ag.sample_path([V(*c) for c in HEAD_CTRL], 10)
    ra = ag.lerp_list([0.20, 0.235, 0.225, 0.195, 0.16, 0.12, 0.085, 0.062, 0.046, 0.034], 10)
    rb = ag.lerp_list([0.235, 0.285, 0.275, 0.235, 0.185, 0.132, 0.092, 0.068, 0.05, 0.036], 10)

    def head_mod(th, u, i):
        dth = min(th, TAU - th)
        brow = ag.smoothstep(0.12, 0.30, u) * (1.0 - ag.smoothstep(0.50, 0.70, u))
        brow_r = 0.18 * math.exp(-((dth - 0.72) / 0.30) ** 2) * brow
        crest = 0.08 * max(0.0, math.cos(th)) ** 10
        cheek = 0.10 * math.exp(-((dth - 1.72) / 0.35) ** 2) * ag.smoothstep(0.03, 0.20, u) * (1.0 - ag.smoothstep(0.42, 0.62, u))
        angular = 0.04 * math.cos(4 * th)
        snout = 0.035 * math.exp(-((dth - 0.6) / 0.4) ** 2) * ag.smoothstep(0.55, 0.8, u)
        return 1.0 + brow_r + crest + cheek + angular * (1 - 0.5 * u) + snout

    d = ag.ring_loft(path, ra, rb, segs=13, ref_up=(0, 0, 1), closed=True, cap_start=True,
                     cap_end=True, cap_bulge_start=0.03, cap_bulge_end=0.015, mod=head_mod,
                     uv_repeat=(1.4, 1.8))
    objs.append(_shell('wyvern_skull', d, 'wy_hide', _rigid('head'), segs, subsurf=1))

    # ---- Hinged lower jaw
    jpath = ag.sample_path([V(*c) for c in JAW_CTRL], 8)
    jra = ag.lerp_list([0.125, 0.108, 0.088, 0.068, 0.05, 0.036, 0.026, 0.018], 8)
    jrb = ag.lerp_list([0.235, 0.205, 0.17, 0.13, 0.092, 0.062, 0.04, 0.026], 8)

    def jaw_mod(th, u, i):
        dth = min(th, TAU - th)
        chin = 0.08 * max(0.0, math.cos(th)) ** 10
        mandible = 0.07 * math.exp(-((dth - 0.55) / 0.3) ** 2)
        return 1.0 + chin + mandible + 0.035 * math.cos(4 * th)

    d = ag.ring_loft(jpath, jra, jrb, segs=11, ref_up=(0, 0, 1), closed=True, cap_start=True,
                     cap_end=True, cap_bulge_start=0.02, cap_bulge_end=0.012, mod=jaw_mod,
                     uv_repeat=(1.2, 1.5))
    objs.append(_shell('wyvern_jaw', d, 'wy_hide', _rigid('jaw'), segs, subsurf=1))

    # ---- Rows of sculpted ivory fangs
    def tooth_mesh(base, direction, length, r0, curve=0.16):
        b = Vector(base)
        dirv = Vector(direction).normalized()
        back = V(0, 0.9, 0.0) * curve
        pts = [b, b + dirv * (length * 0.45) + back * (length * 0.25),
               b + dirv * (length * 0.82) + back * (length * 0.7),
               b + dirv * length + back * (length * 1.1)]
        rr = [r0, r0 * 0.85, r0 * 0.5, r0 * 0.10]
        return ag.ring_loft(pts, rr, rr, segs=6, ref_up=(0, 1, 0), closed=True,
                            cap_start=True, cap_end=True, cap_bulge_end=length * 0.05,
                            uv_repeat=(0.4, 0.5))

    upper_gums = [(-2.16, 2.86, 0.235, 0.28), (-2.36, 2.80, 0.22, 0.27),
                  (-2.58, 2.72, 0.17, 0.20), (-2.76, 2.65, 0.11, 0.13),
                  (-2.85, 2.61, 0.065, 0.08)]
    lower_gums = [(-2.08, 2.64, 0.118, 0.225), (-2.26, 2.52, 0.10, 0.19),
                  (-2.46, 2.43, 0.082, 0.15), (-2.64, 2.37, 0.058, 0.092),
                  (-2.78, 2.34, 0.030, 0.052)]
    for side in (-1.0, 1.0):
        for k in range(7):
            t = k / 6.0
            yy = -2.25 - 0.57 * t
            zc, ra_h, rb_h = _interp_ctrl(upper_gums, yy)
            lengths = [0.060, 0.075, 0.088, 0.098, 0.125, 0.200, 0.135]
            L = lengths[k]
            gx = side * rb_h * 0.72
            gz = zc - ra_h * 0.80
            d = tooth_mesh((gx, yy, gz), (side * 0.10, 0.10, -1.0), L, 0.022 if k == 5 else 0.0155)
            objs.append(_shell(f'fang_upper_{int(side)}_{k}', d, 'wy_bone', _rigid('head'), segs, subsurf=0))
        for k in range(6):
            t = k / 5.0
            yy = -2.22 - 0.52 * t
            zc, ra_j, rb_j = _interp_ctrl(lower_gums, yy)
            lengths = [0.060, 0.070, 0.082, 0.092, 0.165, 0.110]
            L = lengths[k]
            gx = side * rb_j * 0.70
            gz = zc + ra_j * 0.72
            d = tooth_mesh((gx, yy, gz), (side * 0.10, 0.08, 1.0), L, 0.019 if k == 4 else 0.014)
            objs.append(_shell(f'fang_lower_{int(side)}_{k}', d, 'wy_bone', _rigid('jaw'), segs, subsurf=0))

    # ---- Glowing amber-ember eyes (emissive, seated proud on the skull beneath the brows)
    head_gums = [(-2.14, 2.86, 0.235, 0.285), (-2.36, 2.80, 0.225, 0.275)]
    for side in (-1.0, 1.0):
        zc_e, ra_e, rb_e = _interp_ctrl(head_gums, -2.285)
        th_e = 1.28
        ex = rb_e * math.sin(th_e) * 1.07 + 0.008
        ez = zc_e + ra_e * math.cos(th_e) * 1.07
        ep = [V(side * (ex - 0.018), -2.335, ez - 0.010), V(side * (ex + 0.004), -2.288, ez + 0.004),
              V(side * (ex + 0.000), -2.240, ez - 0.002), V(side * (ex - 0.022), -2.205, ez - 0.014)]
        d = ag.ring_loft(ep, [0.018, 0.038, 0.034, 0.014], [0.020, 0.042, 0.038, 0.015],
                         segs=10, ref_up=(0, 0, 1), closed=True, cap_start=True, cap_end=True,
                         uv_repeat=(0.4, 0.4))
        objs.append(_shell(f'eye_{int(side)}', d, 'wy_eye', _rigid('head'), segs, subsurf=1))
        # dark obsidian eyelid / socket shard framing the ember eye
        lid_path = [V(side * (ex - 0.01), -2.36, ez + 0.046), V(side * (ex + 0.035), -2.29, ez + 0.058),
                    V(side * (ex + 0.026), -2.20, ez + 0.042), V(side * (ex - 0.02), -2.16, ez + 0.022)]
        lr = [0.016, 0.026, 0.024, 0.010]
        d = ag.ring_loft(lid_path, lr, [r * 0.55 for r in lr], segs=7, ref_up=(0, 0, 1), closed=True,
                         cap_start=True, cap_end=True, uv_repeat=(0.4, 0.6))
        objs.append(_shell(f'eye_brow_{int(side)}', d, 'wy_obsidian', _rigid('head'), segs,
                           subsurf=0, shade_smooth=False))

    # ---- Nostrils
    for side in (-1.0, 1.0):
        d = ag.ring_loft([V(side * 0.032, -2.822, 2.650), V(side * 0.038, -2.838, 2.646),
                          V(side * 0.032, -2.848, 2.640)],
                         [0.008, 0.011, 0.006], [0.010, 0.014, 0.007], segs=7, ref_up=(0, 0, 1),
                         closed=True, cap_start=True, cap_end=True)
        objs.append(_shell(f'nostril_{int(side)}', d, 'wy_obsidian', _rigid('head'), segs, subsurf=0,
                           shade_smooth=False))

    # ---- Antler crown: gnarled branching obsidian-bone beams + 4 tines per side
    for side, suffix in ((1.0, 'l'), (-1.0, 'r')):
        beam = ag.sample_path([V(c[0] * side, c[1], c[2]) for c in ANTLER_BEAM], 10)
        b_ra = ag.lerp_list([0.098, 0.096, 0.086, 0.076, 0.065, 0.053, 0.042, 0.032, 0.022, 0.010], 10)
        b_rb = [r * 0.92 for r in b_ra]

        def antler_mod(th, u, i, sd=side):
            n = 1.0 + 0.17 * ag.wobble(u, 2.7 + sd * 1.3, 4.0) + 0.11 * math.cos(5 * th + 3.0 * u) \
                + 0.07 * math.cos(3 * th - 2.0 * u)
            return max(0.72, n)

        d = ag.ring_loft(beam, b_ra, b_rb, segs=8, ref_up=(0, 1, 0), closed=True, cap_start=True,
                         cap_end=True, cap_bulge_end=0.02, mod=antler_mod, uv_repeat=(0.8, 2.0))
        for v in d['verts']:
            if v.z > 3.396:
                v.z = 3.396
        objs.append(_shell(f'antler_beam_{suffix}', d, 'wy_bone', _rigid(f'antler_{suffix}_01'), segs,
                           subsurf=1))
        tine_bones = {1: f'antler_{suffix}_01', 2: f'antler_{suffix}_02',
                      3: f'antler_{suffix}_03', 4: f'antler_{suffix}_01',
                      5: f'antler_{suffix}_03', 6: f'antler_{suffix}_01'}
        tine_radii = {1: [0.056, 0.046, 0.034, 0.020, 0.006],
                      2: [0.052, 0.042, 0.031, 0.018, 0.006],
                      3: [0.044, 0.036, 0.026, 0.015, 0.005],
                      4: [0.040, 0.032, 0.022, 0.012, 0.004],
                      5: [0.030, 0.024, 0.017, 0.010, 0.004],
                      6: [0.034, 0.027, 0.019, 0.011, 0.004]}
        for ti, ctrl in ANTLER_TINES.items():
            tpath = ag.sample_path([V(c[0] * side, c[1], c[2]) for c in ctrl], 5)
            tr = tine_radii[ti]
            d = ag.ring_loft(tpath, tr, [r * 0.9 for r in tr], segs=7, ref_up=(0, 1, 0), closed=True,
                             cap_start=True, cap_end=True, cap_bulge_end=0.035,
                             mod=lambda th, u, i: 1.0 + 0.17 * ag.wobble(u, 1.9, 4.0) + 0.10 * math.cos(4 * th + u * 3),
                             uv_repeat=(0.5, 1.2))
            for v in d['verts']:
                if v.z > 3.396:
                    v.z = 3.396
            objs.append(_shell(f'antler_tine_{ti}_{suffix}', d, 'wy_bone', _rigid(tine_bones[ti]), segs,
                               subsurf=1))
        # Obsidian brow horns over the eyes
        hp = ag.sample_path([V(side * 0.19, -2.20, 2.85), V(side * 0.26, -2.10, 2.91),
                             V(side * 0.32, -1.98, 2.93), V(side * 0.38, -1.84, 2.90)], 6)
        hr = [0.060, 0.052, 0.042, 0.031, 0.019, 0.005]
        d = ag.ring_loft(hp, hr, [r * 0.9 for r in hr], segs=8, ref_up=(0, 1, 0), closed=True,
                         cap_start=True, cap_end=True, cap_bulge_end=0.015,
                         mod=lambda th, u, i: 1.0 + 0.10 * math.cos(4 * th + 2 * u), uv_repeat=(0.5, 0.8))
        objs.append(_shell(f'brow_horn_{suffix}', d, 'wy_obsidian', _rigid(f'brow_horn_{suffix}'), segs,
                           subsurf=1, shade_smooth=False))
        # Cheek / mandible barbels sweeping back from the jaw hinge
        cp = ag.sample_path([V(side * 0.19, -2.16, 2.61), V(side * 0.27, -2.04, 2.55),
                             V(side * 0.35, -1.86, 2.46)], 5)
        cr = [0.050, 0.040, 0.029, 0.016, 0.004]
        d = ag.ring_loft(cp, cr, [r * 0.9 for r in cr], segs=7, ref_up=(0, 1, 0), closed=True,
                         cap_start=True, cap_end=True, cap_bulge_end=0.01,
                         mod=lambda th, u, i: 1.0 + 0.10 * math.cos(4 * th + 2 * u), uv_repeat=(0.4, 0.7))
        objs.append(_shell(f'cheek_barbel_{suffix}', d, 'wy_bone', _rigid('head'), segs, subsurf=1))
    return objs


# ---------------------------------------------------------------- legs


def _build_legs(bones, segs):
    objs = []
    fl, rl = FRONT_LEG, REAR_LEG

    def paw_ring(y, cx, w, h, sole=0.0):
        return [
            V(cx - w, y, sole + 0.004), V(cx - w * 1.02, y, sole + h * 0.34),
            V(cx - w * 0.86, y, sole + h * 0.72), V(cx - w * 0.44, y, sole + h * 0.96),
            V(cx, y, sole + h), V(cx + w * 0.44, y, sole + h * 0.96),
            V(cx + w * 0.86, y, sole + h * 0.72), V(cx + w * 1.02, y, sole + h * 0.34),
            V(cx + w, y, sole + 0.004), V(cx + w * 0.5, y, sole), V(cx, y, sole),
            V(cx - w * 0.5, y, sole),
        ]

    def muscle_mod(base=1.0):
        def fn(th, u, i):
            return base * (1.0 + 0.07 * math.cos(2 * th) + 0.06 * math.sin(2 * th + 0.8) * math.sin(math.pi * u)
                           + 0.014 * ag.wobble(u, 5.2, 3.0))
        return fn

    def limb(parts, name, ctrl, ra_l, rb_l, mat, weight, subsurf=1, segs_n=8, ref_up=(0, -1, 0),
             extra_mod=None):
        path = ag.sample_path([V(*c) if not isinstance(c, Vector) else c for c in ctrl], segs_n)
        ra = ag.lerp_list(ra_l, segs_n)
        rb = ag.lerp_list(rb_l, segs_n)

        def mod(th, u, i):
            m = muscle_mod()(th, u, i)
            if extra_mod is not None:
                m *= extra_mod(th, u, i)
            return m
        d = ag.ring_loft(path, ra, rb, segs=11, ref_up=ref_up, closed=True, cap_start=True,
                         cap_end=True, mod=mod, uv_repeat=(1.2, 1.6))
        parts.append(_shell(name, d, mat, weight, segs, subsurf=subsurf, smooth_iters=2))

    def build_side():
        parts = []
        sh, el, ca, ba, toe = fl['shoulder'], fl['elbow'], fl['carpus'], fl['ball'], fl['toe']
        # ---- FRONT LEG
        # Deltoid / scapula muscle mass wrapping shoulder and blending into withers
        spath_ctrl = [el.lerp(sh, 0.02) + V(-0.01, 0.02, -0.03), el.lerp(sh, 0.32) + V(-0.02, 0.02, 0.0),
                      el.lerp(sh, 0.62) + V(-0.02, 0.02, 0.02), sh + V(-0.02, 0.02, 0.10),
                      sh + V(-0.12, 0.14, 0.28), V(0.30, -0.74, 2.34)]
        limb(parts, 'f_shoulder_hide', spath_ctrl,
             [0.115, 0.15, 0.185, 0.205, 0.215, 0.20, 0.165, 0.12],
             [0.105, 0.135, 0.165, 0.18, 0.19, 0.175, 0.145, 0.105],
             'wy_hide', _smooth(['spine_04', 'f_scapula_l', 'f_upper_l'], power=2.6, smooth=2), segs_n=8)
        # Upper arm
        fdir = (sh - el).normalized()
        limb(parts, 'f_upper_hide', [el - fdir * 0.03, el.lerp(sh, 0.28), el.lerp(sh, 0.58),
                                     el.lerp(sh, 0.84), sh + fdir * 0.03],
             [0.095, 0.13, 0.155, 0.162, 0.15, 0.135, 0.12, 0.105],
             [0.088, 0.118, 0.142, 0.148, 0.138, 0.124, 0.11, 0.095],
             'wy_hide', _smooth(['f_scapula_l', 'f_upper_l', 'f_lower_l'], power=2.8, smooth=2), segs_n=8)
        # Forearm
        bdir = (el - ca).normalized()
        limb(parts, 'f_lower_hide', [ca - bdir * 0.03, ca.lerp(el, 0.30), ca.lerp(el, 0.60),
                                     ca.lerp(el, 0.85), el + bdir * 0.035],
             [0.086, 0.108, 0.130, 0.140, 0.135, 0.122, 0.106, 0.090],
             [0.079, 0.10, 0.12, 0.13, 0.125, 0.112, 0.098, 0.083],
             'wy_hide', _smooth(['f_upper_l', 'f_lower_l', 'f_metacarpal_l'], power=2.8, smooth=2), segs_n=8)
        # Metacarpal cannon
        cdir = (ca - ba).normalized()
        limb(parts, 'f_metacarpal_hide', [ba - cdir * 0.02, ba.lerp(ca, 0.28), ba.lerp(ca, 0.58),
                                          ba.lerp(ca, 0.84), ca + cdir * 0.03],
             [0.108, 0.096, 0.086, 0.080, 0.085, 0.092, 0.100],
             [0.100, 0.088, 0.079, 0.074, 0.079, 0.085, 0.092],
             'wy_hide', _smooth(['f_lower_l', 'f_metacarpal_l', 'f_paw_l'], power=2.8, smooth=2),
             segs_n=7, ref_up=(0, -1, 0))

        # ---- REAR LEG
        hip, kn, ho, rba = rl['hip'], rl['knee'], rl['hock'], rl['ball']
        limb(parts, 'r_haunch_hide',
             [kn - (hip - kn).normalized() * 0.03, kn.lerp(hip, 0.24), kn.lerp(hip, 0.48),
              kn.lerp(hip, 0.72), kn.lerp(hip, 0.90) + V(0.0, 0.05, 0.14),
              V(0.37, 0.90, 2.18), V(0.36, 0.86, 2.08)],
             [0.115, 0.16, 0.205, 0.238, 0.252, 0.242, 0.212, 0.17, 0.125],
             [0.105, 0.146, 0.185, 0.214, 0.226, 0.216, 0.190, 0.152, 0.112],
             'wy_hide', _smooth(['pelvis', 'r_hip_l', 'r_thigh_l', 'r_shin_l'], power=2.6, smooth=2),
             segs_n=9)
        kdir = (ho - kn).normalized()
        limb(parts, 'r_shin_hide',
             [ho - kdir * 0.03, ho.lerp(kn, 0.30), ho.lerp(kn, 0.60), ho.lerp(kn, 0.85),
              kn + kdir * 0.04],
             [0.088, 0.112, 0.137, 0.148, 0.145, 0.130, 0.112, 0.094],
             [0.080, 0.102, 0.125, 0.135, 0.132, 0.118, 0.102, 0.085],
             'wy_hide', _smooth(['r_thigh_l', 'r_shin_l', 'r_hock_l'], power=2.8, smooth=2), segs_n=8)
        hdir = (ho - rba).normalized()
        limb(parts, 'r_hock_hide',
             [rba - hdir * 0.02, rba.lerp(ho, 0.30), rba.lerp(ho, 0.62), rba.lerp(ho, 0.86),
              ho + hdir * 0.035],
             [0.110, 0.096, 0.084, 0.080, 0.086, 0.095, 0.104],
             [0.101, 0.088, 0.077, 0.073, 0.079, 0.087, 0.096],
             'wy_hide', _smooth(['r_shin_l', 'r_hock_l', 'r_paw_l'], power=2.8, smooth=2),
             segs_n=7, ref_up=(0, -1, 0))

        # ---- PAWS & TOES (front & rear)
        def build_paw(prefix, cx, y0, y1, h_scale, bone_chain, toe_bone):
            res = []
            span = y0 - y1
            rings = [
                paw_ring(y0, cx, 0.088, 0.134 * h_scale),
                paw_ring(y0 - span * 0.26, cx, 0.128, 0.178 * h_scale),
                paw_ring(y0 - span * 0.58, cx, 0.142, 0.172 * h_scale),
                paw_ring(y1, cx, 0.118, 0.126 * h_scale),
            ]
            d = ag.loft_rings(rings, closed_ring=True, cap_start=True, cap_end=True,
                              cap_bulge_start=0.018, cap_bulge_end=0.014, uv_repeat=(1.2, 1.2))
            pad = _shell(f'{prefix}_paw_pad', d, 'wy_hide',
                         _smooth(bone_chain, power=2.8, smooth=2), segs, subsurf=1, smooth_iters=2)
            # flatten the sole onto z = 0.0 exactly
            mz = min(v.co.z for v in pad.data.vertices)
            for v in pad.data.vertices:
                if v.co.z < 0.016:
                    v.co.z = max(0.0, v.co.z - mz)
            pad.data.update()
            res.append(pad)

            splay = [-0.145, 0.0, 0.165]
            for ti, off in enumerate(splay):
                base = V(cx + off * 0.28, y1 + 0.03, 0.106)
                mid = V(cx + off * 0.72, y1 - 0.17, 0.080)
                knu = V(cx + off, y1 - 0.31, 0.058)
                tpath = [base, base.lerp(mid, 0.55), mid, mid.lerp(knu, 0.6), knu]
                tra = [0.066, 0.062, 0.054, 0.046, 0.036]
                trb = [0.060, 0.056, 0.049, 0.042, 0.034]
                d = ag.ring_loft(tpath, tra, trb, segs=9, ref_up=(0, 0, 1), closed=True,
                                 cap_start=True, cap_end=True,
                                 mod=lambda th, u, i: 1.0 + 0.11 * math.exp(-((u - 0.55) / 0.16) ** 2) * max(0.0, math.cos(th)) ** 4,
                                 uv_repeat=(0.8, 1.0))
                res.append(_shell(f'{prefix}_toe_{ti}', d, 'wy_hide',
                                  _smooth(bone_chain + [toe_bone], power=2.8, smooth=1), segs,
                                  subsurf=0, smooth_iters=1))
                cpath = [V(knu.x, knu.y + 0.02, knu.z + 0.022), V(knu.x + off * 0.05, knu.y - 0.085, 0.060),
                         V(knu.x + off * 0.10, knu.y - 0.18, 0.032), V(knu.x + off * 0.14, knu.y - 0.25, 0.013)]
                cra = [0.040, 0.034, 0.022, 0.005]
                d = ag.ring_loft(cpath, cra, [r * 0.85 for r in cra], segs=8, ref_up=(0, 0, 1),
                                 closed=True, cap_start=True, cap_end=True, cap_bulge_end=0.022,
                                 mod=lambda th, u, i: 1.0 + 0.12 * math.cos(2 * th),
                                 uv_repeat=(0.5, 0.8))
                res.append(_shell(f'{prefix}_claw_{ti}', d, 'wy_obsidian', _rigid(toe_bone), segs,
                                  subsurf=0, bevel=None, shade_smooth=False))
            return res

        parts += build_paw('f', fl['ball'].x, fl['ball'].y + 0.15, fl['ball'].y - 0.19, 1.0,
                           ['f_metacarpal_l', 'f_paw_l', 'f_toe_l'], 'f_toe_l')
        parts += build_paw('r', rl['ball'].x, rl['ball'].y + 0.17, rl['ball'].y - 0.20, 1.08,
                           ['r_hock_l', 'r_paw_l', 'r_toe_l'], 'r_toe_l')
        return parts

    left_parts = build_side()
    objs.extend(left_parts)
    for obj in left_parts:
        nm = obj.name[:-2] + '_r' if obj.name.endswith('_l') else obj.name + '_r'
        objs.append(_mirror_shell(obj, nm))
    return objs


# ---------------------------------------------------------------- wings


def _spar_point(ctrl, s):
    pts = [V(*c) for c in ctrl]
    t = max(0.0, min(1.0, s)) * (len(pts) - 1)
    i = min(int(t), len(pts) - 2)
    f = t - i
    # smooth interpolation (smoothstep on local segment)
    p = pts[i].lerp(pts[i + 1], f)
    return p


def _build_wings(bones, segs):
    objs = []

    def build_wing_left():
        parts = []
        # ---- Wing arm: wing_shoulder -> wing_elbow -> wing_wrist -> hub
        apath = ag.sample_path([WING_HUB, WING_WRIST, V(1.52, -0.72, 3.14), V(1.24, -0.60, 3.08),
                                V(0.96, -0.50, 2.98), V(0.72, -0.54, 2.76), V(0.50, -0.62, 2.54),
                                V(0.32, -0.70, 2.34)], 12)
        ara = ag.lerp_list([0.060, 0.072, 0.086, 0.098, 0.110, 0.122, 0.132, 0.140, 0.146, 0.146, 0.138, 0.118], 12)
        arb = ag.lerp_list([0.064, 0.078, 0.092, 0.104, 0.116, 0.128, 0.138, 0.146, 0.150, 0.148, 0.138, 0.118], 12)

        def arm_mod(th, u, i):
            elbow = math.exp(-((u - 0.42) / 0.10) ** 2)
            shoulder = math.exp(-((u - 0.88) / 0.12) ** 2)
            return 1.0 + 0.07 * elbow * math.cos(2 * th) + 0.06 * shoulder * math.cos(2 * th + 0.6) \
                + 0.012 * ag.wobble(u, 2.2, 3.0)

        d = ag.ring_loft(apath, ara, arb, segs=11, ref_up=(0, -1, 0), closed=True, cap_start=True,
                         cap_end=True, cap_bulge_start=0.02, cap_bulge_end=0.03, mod=arm_mod,
                         uv_repeat=(1.4, 2.2))
        parts.append(_shell('wing_arm_l', d, 'wy_hide',
                            _smooth(['spine_04', 'wing_shoulder_l', 'wing_elbow_l', 'wing_wrist_l'], power=2.5, smooth=2),
                            segs, subsurf=1, smooth_iters=2))
        # shoulder muscle mass tying the wing to the dorsal scapula
        smpath = ag.sample_path([V(0.30, -0.70, 2.30), V(0.42, -0.65, 2.44), V(0.56, -0.58, 2.58),
                                 V(0.70, -0.54, 2.72)], 6)
        smra = ag.lerp_list([0.175, 0.185, 0.170, 0.140, 0.105, 0.068], 6)
        smrb = [r * 0.82 for r in smra]
        d = ag.ring_loft(smpath, smra, smrb, segs=10, ref_up=(0, 0, 1), closed=True, cap_start=True,
                         cap_end=True, mod=lambda th, u, i: 1.0 + 0.05 * math.cos(2 * th) +
                         0.015 * ag.wobble(u, 3.9, 3.0), uv_repeat=(1.0, 1.2))
        parts.append(_shell('wing_shoulder_muscle_l', d, 'wy_hide',
                            _smooth(['spine_04', 'wing_shoulder_l', 'wing_elbow_l'], power=2.6, smooth=2),
                            segs, subsurf=1, smooth_iters=2))
        # elbow spur (obsidian, rigid wing_elbow_l)
        ep = ag.sample_path([V(0.96, -0.50, 2.98), V(0.93, -0.36, 3.08), V(0.92, -0.20, 3.13)], 5)
        er = [0.042, 0.034, 0.024, 0.013, 0.004]
        d = ag.ring_loft(ep, er, [r * 0.8 for r in er], segs=7, ref_up=(1, 0, 0), closed=True,
                         cap_start=True, cap_end=True, cap_bulge_end=0.012,
                         mod=lambda th, u, i: 1.0 + 0.10 * math.cos(4 * th), uv_repeat=(0.4, 0.7))
        parts.append(_shell('wing_elbow_spur_l', d, 'wy_obsidian', _rigid('wing_elbow_l'), segs,
                            subsurf=0, bevel=(0.002, 1), shade_smooth=False))
        # wrist talon (obsidian, rigid wing_wrist_l)
        tp = ag.sample_path([V(1.78, -0.78, 3.18), V(1.82, -0.90, 3.13), V(1.84, -1.02, 3.02)], 5)
        tr = [0.038, 0.031, 0.022, 0.012, 0.004]
        d = ag.ring_loft(tp, tr, [r * 0.85 for r in tr], segs=7, ref_up=(0, 0, 1), closed=True,
                         cap_start=True, cap_end=True, cap_bulge_end=0.012,
                         mod=lambda th, u, i: 1.0 + 0.10 * math.cos(4 * th), uv_repeat=(0.4, 0.7))
        parts.append(_shell('wing_wrist_talon_l', d, 'wy_obsidian', _rigid('wing_wrist_l'), segs,
                            subsurf=0, bevel=(0.002, 1), shade_smooth=False))

        # ---- 4 wing finger spars + obsidian claw tips
        spar_radii = {
            1: [0.062, 0.053, 0.044, 0.034, 0.023, 0.011],
            2: [0.058, 0.049, 0.040, 0.031, 0.021, 0.010],
            3: [0.054, 0.046, 0.037, 0.028, 0.019, 0.009],
            4: [0.051, 0.043, 0.034, 0.026, 0.018, 0.009],
        }
        for fi in range(1, 5):
            ctrl = SPAR_CTRL[fi]
            fpath = ag.sample_path([V(*c) for c in ctrl], 8)
            rr = ag.lerp_list(spar_radii[fi], 8)

            def spar_mod(th, u, i):
                knuckle = math.exp(-((u - 0.24) / 0.10) ** 2)
                return 1.0 + 0.16 * knuckle + 0.02 * math.cos(4 * th) + 0.01 * ag.wobble(u, fi * 1.4, 3.0)

            d = ag.ring_loft(fpath, rr, [r * 0.88 for r in rr], segs=9, ref_up=(0, 0, 1), closed=True,
                             cap_start=True, cap_end=True, cap_bulge_end=0.02, mod=spar_mod,
                             uv_repeat=(0.7, 1.6))
            parts.append(_shell(f'wing_spar_{fi}_l', d, 'wy_hide', _rigid(f'wing_finger_{fi}_l'), segs,
                                subsurf=0, shade_smooth=True))
            # claw tip
            tip = Vector(ctrl[-1])
            prev = Vector(ctrl[-2])
            tdir = (tip - prev).normalized()
            cpath = ag.sample_path([tip - tdir * 0.04, tip + tdir * 0.055 + V(0, 0, -0.020),
                                    tip + tdir * 0.125 + V(0, 0, -0.070)], 4)
            cr = [0.028, 0.023, 0.014, 0.003]
            d = ag.ring_loft(cpath, cr, [r * 0.8 for r in cr], segs=7, ref_up=(0, 0, 1), closed=True,
                             cap_start=True, cap_end=True, cap_bulge_end=0.018,
                             mod=lambda th, u, i: 1.0 + 0.10 * math.cos(2 * th), uv_repeat=(0.4, 0.5))
            parts.append(_shell(f'wing_claw_{fi}_l', d, 'wy_obsidian', _rigid(f'wing_finger_{fi}_l'), segs,
                                subsurf=0, bevel=(0.0015, 1), shade_smooth=False))

        # ---- Wing membranes (4 scalloped panels, solidified closed shells)
        mem_bones = ['wing_shoulder_l', 'wing_elbow_l', 'wing_wrist_l',
                     'wing_finger_1_l', 'wing_finger_2_l', 'wing_finger_3_l', 'wing_finger_4_l', 'spine_04']

        def membrane_panel(name, point_fn, cols_m=11, rows_m=6):
            verts = []
            faces = []
            fuvs = []
            for ci in range(cols_m):
                s = ci / (cols_m - 1)
                for ri in range(rows_m):
                    t = ri / (rows_m - 1)
                    verts.append(point_fn(s, t))
            for ci in range(cols_m - 1):
                for ri in range(rows_m - 1):
                    a = ci * rows_m + ri
                    b = (ci + 1) * rows_m + ri
                    c = (ci + 1) * rows_m + ri + 1
                    e = ci * rows_m + ri + 1
                    faces.append((a, b, c, e))
                    u0 = ci / (cols_m - 1) * 1.4
                    u1 = (ci + 1) / (cols_m - 1) * 1.4
                    v0 = ri / (rows_m - 1) * 1.1
                    v1 = (ri + 1) / (rows_m - 1) * 1.1
                    fuvs.append(((u0, v0), (u1, v0), (u1, v1), (u0, v1)))
            data = {'verts': verts, 'faces': faces, 'face_uvs': fuvs, 'cols': cols_m, 'rows': rows_m}
            obj = ag.obj_from_loft(name, data, mat='wy_wing')
            ag.finish_shell(obj, subsurf=0, solidify=0.010, bevel=None)
            ag.assign_weights(obj, _smooth(mem_bones, power=2.6, smooth=1), SEGS, smooth_iters=1)
            return obj

        def make_inter_panel(i, j):
            ca, cb = SPAR_CTRL[i], SPAR_CTRL[j]

            def fn(s, t):
                s_eff = (0.025 + 0.975 * s) * (1.0 - 0.38 * (math.sin(math.pi * t) ** 1.3) * (s ** 2))
                pa = _spar_point(ca, s_eff)
                pb = _spar_point(cb, s_eff)
                p = pa.lerp(pb, t)
                # membranous billow and wrinkles
                sag = math.sin(math.pi * s_eff) * math.sin(math.pi * t)
                p.z -= 0.095 * sag * (1.0 - 0.25 * t)
                p.y += 0.05 * sag * (0.8 if i >= 2 else 0.45)
                p.z += 0.018 * math.sin(TAU * (s * 2.5 + t * 1.2)) * sag
                return p
            return fn

        # inner panel between finger 4 and the body flank / wing arm
        flank_ctrl = [V(0.56, -0.56, 2.66), V(0.49, -0.34, 2.46), V(0.44, -0.04, 2.28),
                      V(0.42, 0.28, 2.12), V(0.42, 0.56, 2.04), V(0.45, 0.74, 2.02)]

        def flank_point(s):
            t = max(0.0, min(1.0, s)) * (len(flank_ctrl) - 1)
            idx = min(int(t), len(flank_ctrl) - 2)
            f = t - idx
            return flank_ctrl[idx].lerp(flank_ctrl[idx + 1], f)

        def fn_inner(s, t):
            s_eff = s * (1.0 - 0.36 * (math.sin(math.pi * t) ** 1.3) * (s ** 2))
            pb = _spar_point(SPAR_CTRL[4], s_eff)
            pf = flank_point(s_eff)
            p = pf.lerp(pb, t)
            sag = math.sin(math.pi * s_eff) * math.sin(math.pi * t)
            p.z -= 0.085 * sag
            p.y += 0.06 * sag
            p.z += 0.016 * math.sin(TAU * (s * 2.2 - t * 1.0)) * sag
            return p

        for (i, j) in ((1, 2), (2, 3), (3, 4)):
            parts.append(membrane_panel(f'wing_membrane_{i}{j}_l', make_inter_panel(i, j)))
        parts.append(membrane_panel('wing_membrane_inner_l', fn_inner))

        # ---- Raised vein ridges on the membrane
        def vein_tube(name, path_pts, r0=0.017, r1=0.005):
            n = len(path_pts)
            rr = ag.lerp_list([r0, r0 * 0.8, r0 * 0.55, r1], n)
            d = ag.ring_loft(path_pts, rr, [r * 0.8 for r in rr], segs=6, ref_up=(0, 0, 1),
                             closed=True, cap_start=True, cap_end=True, uv_repeat=(0.4, 1.4))
            obj = _shell(name, d, 'wy_wing', _smooth(mem_bones, power=2.6, smooth=1), segs,
                         subsurf=0, smooth_iters=1)
            return obj

        for (i, j) in ((1, 2), (2, 3), (3, 4)):
            fn = make_inter_panel(i, j)
            pts = [fn(0.06 + 0.82 * k / 7.0, 0.5) + V(0, 0, 0.012) for k in range(8)]
            parts.append(vein_tube(f'wing_vein_{i}{j}_l', pts))
        fn = fn_inner
        pts = [fn(0.10 + 0.80 * k / 7.0, 0.45) + V(0, 0, 0.012) for k in range(8)]
        parts.append(vein_tube('wing_vein_inner_l', pts))
        return parts

    left_parts = build_wing_left()
    objs.extend(left_parts)
    for obj in left_parts:
        nm = obj.name[:-2] + '_r' if obj.name.endswith('_l') else obj.name + '_r'
        objs.append(_mirror_shell(obj, nm))
    return objs


SEGS = {}


def build_wyvern(bp):
    global SEGS
    ag.RING_SEG_SCALE = 0.85
    bone_specs = build_skeleton_specs()
    SEGS = {b['name']: (Vector(b['head']), Vector(b['tail'])) for b in bone_specs}
    arm_obj = ag.build_armature('AbyssalStagWyvern_Rig', bone_specs)

    parts = []
    parts += _build_body(bone_specs, SEGS)
    parts += _build_head(bone_specs, SEGS)
    parts += _build_legs(bone_specs, SEGS)
    parts += _build_wings(bone_specs, SEGS)

    mesh_obj = ag.join_objects(parts, 'AbyssalStagWyvern_Mesh')
    ag.bind_mesh_to_armature(mesh_obj, arm_obj)

    sp = bp['socket_positions_blender']
    socket_parents = {
        'mouth_vfx': 'jaw', 'claw_l_tip': 'f_toe_l', 'claw_r_tip': 'f_toe_r', 'tail_tip': 'tail_08',
    }
    sockets = {}
    for nm, parent in socket_parents.items():
        sockets[nm] = ag.add_socket_object(nm, parent, arm_obj, sp[nm])
    return {
        'mesh_obj': mesh_obj, 'arm_obj': arm_obj, 'sockets': sockets,
        'bone_names': [b['name'] for b in bone_specs], 'bone_specs': bone_specs, 'parts': parts,
    }
