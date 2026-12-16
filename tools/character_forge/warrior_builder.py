"""Ashen Vanguard hero warrior, greatsword and cloak builders (Blender 5.3)."""

import math
import bpy
from mathutils import Vector

import anatomy_grammar as ag

TAU = math.pi * 2.0


def V(x, y, z):
    return Vector((x, y, z))


_NO_SUBSURF_KEYS = ('trim', 'band', 'ring', 'stud', 'vent', 'ferrule', 'ridge', 'spike', 'prong',
                    'buckle', 'medallion', 'scabbard', 'strap', 'pouch', 'hinge', 'visor_dark',
                    'palm', 'knuckle', 'finger_', 'plume', 'pauldron_fin', 'wing')


def _shell(name, data, mat, weight, bone_segs, subsurf=0, solidify=None, bevel=None, smooth=2,
           shift_min_z=None):
    if any(k in name for k in _NO_SUBSURF_KEYS):
        subsurf = 0
    obj = ag.obj_from_loft(name, data, mat=mat)
    ag.finish_shell(obj, subsurf=subsurf, solidify=solidify, bevel=bevel)
    if shift_min_z is not None:
        mz = min(v.co.z for v in obj.data.vertices)
        dz = shift_min_z - mz
        for v in obj.data.vertices:
            v.co.z += dz
        obj.data.update()
    ag.assign_weights(obj, weight, bone_segs, smooth_iters=smooth)
    if weight.get('mode') == 'rigid':
        bone = weight['bone']
        vg_names = {g.index: g.name for g in obj.vertex_groups}
        for v in obj.data.vertices:
            ws = [(vg_names.get(g.group), g.weight) for g in v.groups if g.weight > 1e-7]
            assert len(ws) == 1 and ws[0][0] == bone and abs(ws[0][1] - 1.0) < 1e-6, \
                f'rigid shell {name} vertex {v.index} has weights {ws} (expected 1.0 {bone})'
    return obj


def _rigid(bone):
    return {'mode': 'rigid', 'bone': bone}


def _smooth(bones, power=3.0, smooth=2):
    return {'mode': 'smooth', 'bones': list(bones), 'power': power, 'smooth': smooth}


# ---------------------------------------------------------------- skeleton definition


def _compute_landmarks(bp):
    P = bp['proportions']
    ang = math.radians(P['arm_drop_deg'])
    ang2 = math.radians(40.0)
    sh = V(P['shoulder_x'], 0.0, P['shoulder_z'])
    upper_dir = V(math.cos(ang), -0.10, -math.sin(ang)).normalized()
    elbow = sh + upper_dir * P['upper_arm_len']
    elbow.y = P['elbow_y']
    fore_dir = V(math.cos(ang2), -0.30, -math.sin(ang2)).normalized()
    wrist = elbow + fore_dir * P['forearm_len']
    wrist.y = P['wrist_y']
    hd = V(math.cos(math.radians(45.0)), -0.06, -math.sin(math.radians(45.0))).normalized()
    pw = V(0.706, 0.0, 0.705).normalized()
    palm = wrist + hd * 0.075
    knuckle = wrist + hd * 0.118
    return {
        'shoulder': sh, 'upper_dir': upper_dir, 'elbow': elbow,
        'fore_dir': fore_dir, 'wrist': wrist, 'hand_dir': hd, 'palm_width': pw,
        'palm': palm, 'knuckle': knuckle,
        'hip': V(P['hip_x'], 0.01, P['hip_z']),
        'knee': V(P['knee_x'], P['knee_y'], P['knee_z']),
        'ankle': V(P['ankle_x'], P['ankle_y'], P['ankle_z']),
        'ball': V(P['ankle_x'] + 0.005, P['ball_y'], 0.035),
        'toe_tip': V(P['ankle_x'] + 0.01, P['toe_tip_y'], 0.025),
    }


def _finger_landmarks(lm):
    """Return left-hand digit chains: name -> [(p0, p1), (p1, p2)] and bases."""
    hd = lm['hand_dir']
    pw = lm['palm_width']
    front = V(0.0, -1.0, 0.0)
    knuckle = lm['knuckle']
    out = {}
    # index .. pinky along palm width (index on outer/up side +pw)
    specs = [('index', 0.029, 0.070), ('middle', 0.010, 0.076),
             ('ring', -0.009, 0.070), ('pinky', -0.027, 0.058)]
    for nm, lat, length in specs:
        base = knuckle + pw * lat + hd * 0.004
        d1 = (hd * math.cos(math.radians(24.0)) - pw * math.sin(math.radians(24.0))).normalized()
        d2 = (hd * math.cos(math.radians(62.0)) - pw * math.sin(math.radians(62.0))).normalized()
        p1 = base + d1 * (length * 0.55)
        p2 = p1 + d2 * (length * 0.48)
        out[nm] = (base, p1, p2)
    # thumb sits on the forward/inner edge of the palm
    tbase = lm['wrist'] + hd * 0.042 + front * 0.026 - pw * 0.010
    td1 = (hd * 0.50 + front * 0.72 - pw * 0.32).normalized()
    td2 = (hd * 0.30 + front * 0.55 - pw * 0.62).normalized()
    tp1 = tbase + td1 * 0.040
    tp2 = tp1 + td2 * 0.033
    out['thumb'] = (tbase, tp1, tp2)
    return out


def build_skeleton_specs(bp, lm):
    P = bp['proportions']
    bones = []

    def add(name, head, tail, parent=None):
        bones.append({'name': name, 'head': tuple(head), 'tail': tuple(tail), 'parent': parent})

    # Core
    add('pelvis', (0, 0.015, P['pelvis_z']), (0, 0.01, P['waist_z']))
    add('spine_01', (0, 0.01, P['waist_z']), (0, 0.0, 1.22), 'pelvis')
    add('spine_02', (0, 0.0, 1.22), (0, -0.01, 1.36), 'spine_01')
    add('chest', (0, -0.01, 1.36), (0, 0.0, P['neck_base_z']), 'spine_02')
    add('neck', (0, 0.0, P['neck_base_z']), (0, 0.0, 1.64), 'chest')
    add('head', (0, 0.0, 1.64), (0, 0.02, P['head_top_z']), 'neck')
    add('plume_01', (0, 0.01, 1.862), (0, 0.12, 1.845), 'head')
    add('plume_02', (0, 0.12, 1.845), (0, 0.24, 1.76), 'plume_01')
    add('plume_03', (0, 0.24, 1.76), (0, 0.37, 1.54), 'plume_02')

    fingers = _finger_landmarks(lm)
    digits = ['thumb', 'index', 'middle', 'ring', 'pinky']
    for s, suffix in ((1.0, 'l'), (-1.0, 'r')):
        def m(p):
            return (p[0] * s, p[1], p[2])
        sh = lm['shoulder']
        el = lm['elbow']
        wr = lm['wrist']
        cl_head = V(0.035 * s, 0.0, P['shoulder_z'] + 0.01)
        add(f'clavicle_{suffix}', m(cl_head), m(sh), 'chest')
        add(f'upper_arm_{suffix}', m(sh), m(el), f'clavicle_{suffix}')
        add(f'upper_arm_twist_{suffix}', m(sh.lerp(el, 0.42)), m(el), f'upper_arm_{suffix}')
        add(f'forearm_{suffix}', m(el), m(wr), f'upper_arm_{suffix}')
        add(f'forearm_twist_{suffix}', m(el.lerp(wr, 0.40)), m(wr), f'forearm_{suffix}')
        add(f'hand_{suffix}', m(wr), m(lm['palm'] + lm['hand_dir'] * 0.055), f'forearm_{suffix}')
        add(f'fingers_{suffix}', m(lm['wrist'] + lm['hand_dir'] * 0.085),
            m(lm['knuckle'] + lm['hand_dir'] * 0.018), f'hand_{suffix}')
        for d in digits:
            p0, p1, p2 = fingers[d]
            add(f'{d}_01_{suffix}', m(p0), m(p1), f'fingers_{suffix}')
            add(f'{d}_02_{suffix}', m(p1), m(p2), f'{d}_01_{suffix}')
        # Legs
        hip, knee, ankle, ball, toe = lm['hip'], lm['knee'], lm['ankle'], lm['ball'], lm['toe_tip']
        add(f'thigh_{suffix}', m(hip), m(knee), 'pelvis')
        add(f'thigh_twist_{suffix}', m(hip.lerp(knee, 0.42)), m(knee), f'thigh_{suffix}')
        add(f'shin_{suffix}', m(knee), m(ankle), f'thigh_{suffix}')
        add(f'foot_{suffix}', m(ankle), m(ball), f'shin_{suffix}')
        add(f'toe_{suffix}', m(ball), m(toe), f'foot_{suffix}')

    # Skirt & cape secondary chains
    add('skirt_front', (0, -0.13, 1.05), (0, -0.17, 0.74), 'pelvis')
    add('skirt_back', (0, 0.15, 1.05), (0, 0.19, 0.74), 'pelvis')
    add('skirt_l', (0.17, 0.01, 1.05), (0.21, 0.01, 0.76), 'pelvis')
    add('skirt_r', (-0.17, 0.01, 1.05), (-0.21, 0.01, 0.76), 'pelvis')
    add('cape_l_01', (0.145, 0.145, 1.50), (0.156, 0.19, 1.28), 'chest')
    add('cape_l_02', (0.156, 0.19, 1.28), (0.166, 0.24, 1.04), 'cape_l_01')
    add('cape_r_01', (-0.145, 0.145, 1.50), (-0.156, 0.19, 1.28), 'chest')
    add('cape_r_02', (-0.156, 0.19, 1.28), (-0.166, 0.24, 1.04), 'cape_r_01')
    return bones


# ---------------------------------------------------------------- organic under-layers


def _build_organic(lm, P):
    objs = []
    # Torso chainmail hauberk core
    path = ag.sample_path([(0, 0.015, 0.96), (0, 0.012, 1.08), (0, 0.0, 1.22),
                           (0, -0.01, 1.38), (0, 0.0, 1.50), (0, 0.01, 1.575)], 9)
    ra = ag.lerp_list([0.122, 0.135, 0.118, 0.105, 0.122, 0.150, 0.158, 0.128, 0.092], 9)
    rb = ag.lerp_list([0.160, 0.175, 0.150, 0.132, 0.150, 0.192, 0.212, 0.175, 0.105], 9)

    def torso_mod(th, u, i):
        chest = ag.smoothstep(0.45, 0.8, u) * (1.0 - ag.smoothstep(0.88, 1.0, u))
        return 1.0 + 0.07 * math.cos(2 * th) + 0.05 * chest * max(0.0, math.cos(th)) ** 4 \
            + 0.03 * max(0.0, -math.cos(th)) ** 4

    d = ag.ring_loft(path, ra, rb, segs=14, mod=torso_mod, closed=True, cap_start=True, cap_end=True,
                     cap_bulge_start=0.03, cap_bulge_end=0.01, uv_repeat=(2.0, 3.0))
    objs.append(_shell('torso_hauberk', d, 'av_mail',
                       _smooth(['pelvis', 'spine_01', 'spine_02', 'chest', 'neck']), SEGS,
                       subsurf=1, smooth=2))

    # Neck
    d = ag.ring_loft([(0, 0.005, 1.515), (0, 0.0, 1.575), (0, 0.0, 1.63), (0, 0.0, 1.675)],
                     [0.072, 0.068, 0.064, 0.060], [0.072, 0.068, 0.064, 0.060],
                     segs=12, closed=True, cap_start=True, cap_end=True, uv_repeat=(2.0, 1.0))
    objs.append(_shell('neck_mail', d, 'av_mail', _smooth(['chest', 'neck', 'head']), SEGS,
                       subsurf=1, smooth=2))

    # Gambeson skirt (solidified open tube, flared, quilted lobes, ragged hem)
    segs = 20
    rows = [1.075, 1.005, 0.925, 0.845, 0.765, 0.70]
    deps = [0.115, 0.132, 0.150, 0.164, 0.176, 0.184]
    wids = [0.146, 0.168, 0.190, 0.210, 0.226, 0.238]
    pts = [(0, 0.005, z) for z in rows]
    path = list(reversed(pts))
    ra = list(reversed(deps))
    rb = list(reversed(wids))

    def skirt_mod(th, u, i):
        return 1.0 + (0.035 + 0.02 * (1 - u)) * math.cos(9 * th + 0.35) + 0.02 * math.sin(3 * th)

    d = ag.ring_loft(path, ra, rb, segs=segs, closed=True, cap_start=False, cap_end=False,
                     mod=skirt_mod, uv_repeat=(2.0, 1.5))
    # ragged / scalloped hem on the first ring (bottom)
    cols = d['cols']
    for j in range(cols):
        th = TAU * j / cols
        notch = 0.045 * (0.5 + 0.5 * math.cos(7 * th + 0.4)) + 0.02 * math.sin(11 * th)
        d['verts'][j].z += notch
    objs.append(_shell('gambeson_skirt', d, 'av_gambeson',
                       _smooth(['pelvis', 'spine_01', 'skirt_front', 'skirt_back', 'skirt_l', 'skirt_r'],
                               power=2.6, smooth=2), SEGS, solidify=0.012, bevel=(0.002, 1), subsurf=1, smooth=2))

    # Left limbs (will be mirrored for right)
    def arm_sleeve_mesh():
        path = ag.sample_path([
            (lm['wrist'].x - 0.01, lm['wrist'].y + 0.005, lm['wrist'].z + 0.012),
            (lm['wrist'].lerp(lm['elbow'], 0.5).x, lm['wrist'].lerp(lm['elbow'], 0.5).y,
             lm['wrist'].lerp(lm['elbow'], 0.5).z),
            lm['elbow'],
            (lm['elbow'].x + lm['upper_dir'].x * 0.11, lm['elbow'].y + 0.01, lm['elbow'].z + 0.078),
            lm['shoulder'] + lm['upper_dir'] * 0.0,
        ], 9)
        ra = ag.lerp_list([0.036, 0.043, 0.052, 0.055, 0.052, 0.056, 0.064, 0.072, 0.078], 9)
        rb = ag.lerp_list([0.038, 0.046, 0.056, 0.058, 0.050, 0.058, 0.068, 0.078, 0.084], 9)
        d = ag.ring_loft(path, ra, rb, segs=12, ref_up=(0, -1, 0), closed=True, cap_start=True, cap_end=True,
                         mod=lambda th, u, i: 1.0 + 0.05 * math.cos(2 * th) +
                         0.05 * math.exp(-((u - 0.62) / 0.16) ** 2) * max(0.0, math.cos(th)) ** 3,
                         cap_bulge_start=0.008, cap_bulge_end=0.01, uv_repeat=(2.0, 3.0))
        return d

    d_left = arm_sleeve_mesh()
    objs.append(_shell('sleeve_l_mail', d_left, 'av_mail',
                       _smooth(['upper_arm_l', 'upper_arm_twist_l', 'forearm_l', 'forearm_twist_l', 'hand_l']),
                       SEGS, subsurf=1, smooth=2))
    objs.append(_shell('sleeve_r_mail', ag.mirror_data(d_left), 'av_mail',
                       _smooth(['upper_arm_r', 'upper_arm_twist_r', 'forearm_r', 'forearm_twist_r', 'hand_r']),
                       SEGS, subsurf=1, smooth=2))

    def thigh_union_mesh():
        path = [
            (0.131, -0.03, 0.535), (0.133, -0.02, 0.62), (0.128, -0.005, 0.75),
            (0.122, 0.005, 0.87), (0.115, 0.01, 0.97),
        ]
        ra = [0.068, 0.080, 0.094, 0.100, 0.096]
        rb = [0.060, 0.070, 0.080, 0.085, 0.082]

        def mod(th, u, i):
            quad = math.exp(-((u - 0.68) / 0.24) ** 2) * max(0.0, math.cos(th)) ** 3
            ham = math.exp(-((u - 0.62) / 0.26) ** 2) * max(0.0, -math.cos(th)) ** 3
            return 1.0 + 0.06 * math.cos(2 * th) + 0.07 * quad + 0.05 * ham

        return ag.ring_loft(path, ra, rb, segs=12, ref_up=(0, -1, 0), closed=True, cap_start=True,
                            cap_end=True, cap_bulge_start=0.015, cap_bulge_end=0.01, mod=mod, uv_repeat=(2.0, 3.0))

    d_left = thigh_union_mesh()
    objs.append(_shell('thigh_l_underlayer', d_left, 'av_mail',
                       _smooth(['thigh_l', 'thigh_twist_l', 'shin_l', 'pelvis']), SEGS, subsurf=1, smooth=2))
    objs.append(_shell('thigh_r_underlayer', ag.mirror_data(d_left), 'av_mail',
                       _smooth(['thigh_r', 'thigh_twist_r', 'shin_r', 'pelvis']), SEGS, subsurf=1, smooth=2))

    def shin_under_mesh():
        path = [(0.135, 0.02, 0.075), (0.136, 0.012, 0.20), (0.135, -0.008, 0.34),
                (0.132, -0.025, 0.46), (0.13, -0.032, 0.535)]
        ra = [0.042, 0.052, 0.070, 0.072, 0.066]
        rb = [0.040, 0.048, 0.064, 0.064, 0.058]

        def mod(th, u, i):
            calf = math.exp(-((u - 0.52) / 0.26) ** 2) * max(0.0, -math.cos(th)) ** 3
            return 1.0 + 0.05 * math.cos(2 * th) + 0.12 * calf

        return ag.ring_loft(path, ra, rb, segs=12, ref_up=(0, -1, 0), closed=True, cap_start=True,
                            cap_end=True, cap_bulge_start=0.01, cap_bulge_end=0.01, mod=mod, uv_repeat=(2.0, 3.0))

    d_left = shin_under_mesh()
    objs.append(_shell('shin_l_leather', d_left, 'av_leather',
                       _smooth(['shin_l', 'foot_l', 'thigh_l']), SEGS, subsurf=1, smooth=2))
    objs.append(_shell('shin_r_leather', ag.mirror_data(d_left), 'av_leather',
                       _smooth(['shin_r', 'foot_r', 'thigh_r']), SEGS, subsurf=1, smooth=2))
    return objs


SEGS = {}


# ---------------------------------------------------------------- armor: torso


def _build_cuirass(bp, lm):
    objs = []
    # Front breastplate (partial arc, solidified fluted Gothic plate)
    path = [(0, 0.004, 1.115), (0, -0.004, 1.225), (0, -0.016, 1.34),
            (0, -0.008, 1.45), (0, 0.004, 1.54), (0, 0.01, 1.585)]
    ra = [0.106, 0.131, 0.155, 0.164, 0.137, 0.106]
    rb = [0.142, 0.166, 0.192, 0.206, 0.190, 0.146]

    def bp_mod(th, u, i):
        dent = 1.0 + 0.012 * ag.wobble(u, 2.3, 3.0)
        return dent * (1.0 + 0.034 * math.cos(6 * th) + 0.10 * max(0.0, math.cos(th)) ** 12
                       + 0.022 * math.exp(-((th - 0.72) / 0.38) ** 2)
                       + 0.022 * math.exp(-((th + 0.72) / 0.38) ** 2))

    d = ag.ring_loft(path, ra, rb, segs=17, closed=False, theta_start=-1.95, theta_end=1.95,
                     cap_start=False, cap_end=False, mod=bp_mod, uv_repeat=(1.5, 1.5))
    objs.append(_shell('breastplate', d, 'av_steel', _rigid('chest'), SEGS,
                       subsurf=1, solidify=0.016, bevel=(0.004, 2), smooth=0))
    # Plackart (lower overlapping abdominal plate)
    path = [(0, 0.004, 1.07), (0, 0.0, 1.16), (0, -0.006, 1.25)]
    ra = [0.112, 0.128, 0.143]
    rb = [0.146, 0.166, 0.182]
    d = ag.ring_loft(path, ra, rb, segs=15, closed=False, theta_start=-1.88, theta_end=1.88,
                     cap_start=False, cap_end=False,
                     mod=lambda th, u, i: 1.0 + 0.03 * math.cos(6 * th) + 0.085 * max(0.0, math.cos(th)) ** 12,
                     uv_repeat=(1.5, 1.0))
    objs.append(_shell('plackart', d, 'av_steel', _rigid('spine_02'), SEGS,
                       subsurf=1, solidify=0.014, bevel=(0.004, 2), smooth=0))
    # Backplate
    path = [(0, 0.006, 1.11), (0, 0.0, 1.24), (0, -0.006, 1.38), (0, 0.0, 1.50), (0, 0.008, 1.575)]
    ra = [0.110, 0.130, 0.146, 0.140, 0.108]
    rb = [0.140, 0.164, 0.184, 0.180, 0.140]
    d = ag.ring_loft(path, ra, rb, segs=13, closed=False, theta_start=math.pi - 1.25, theta_end=math.pi + 1.25,
                     cap_start=False, cap_end=False,
                     mod=lambda th, u, i: 1.0 + 0.026 * math.cos(7 * th) + 0.06 * max(0.0, -math.cos(th)) ** 10,
                     uv_repeat=(1.5, 1.5))
    objs.append(_shell('backplate', d, 'av_steel', _rigid('chest'), SEGS,
                       subsurf=1, solidify=0.016, bevel=(0.004, 2), smooth=0))
    # Lower back plate
    path = [(0, 0.008, 1.075), (0, 0.004, 1.17), (0, 0.0, 1.26)]
    ra = [0.112, 0.128, 0.138]
    rb = [0.146, 0.166, 0.180]
    d = ag.ring_loft(path, ra, rb, segs=11, closed=False, theta_start=math.pi - 1.15, theta_end=math.pi + 1.15,
                     cap_start=False, cap_end=False,
                     mod=lambda th, u, i: 1.0 + 0.022 * math.cos(7 * th) + 0.05 * max(0.0, -math.cos(th)) ** 10,
                     uv_repeat=(1.5, 0.8))
    objs.append(_shell('backplate_lower', d, 'av_steel', _rigid('spine_02'), SEGS,
                       subsurf=1, solidify=0.014, bevel=(0.004, 2), smooth=0))

    # Brass neckline trim & waist trim
    d = ag.ring_loft([(0, 0.008, 1.546), (0, 0.009, 1.556), (0, 0.010, 1.566)],
                     [0.134, 0.130, 0.126], [0.170, 0.165, 0.158], segs=18, closed=False,
                     theta_start=-1.85, theta_end=1.85, cap_start=False, cap_end=False,
                     uv_repeat=(2.0, 0.25))
    objs.append(_shell('cuirass_neck_trim', d, 'av_brass', _rigid('chest'), SEGS,
                       subsurf=1, solidify=0.004, bevel=(0.0015, 1), smooth=0))
    d = ag.ring_loft([(0, 0.003, 1.070), (0, 0.003, 1.080), (0, 0.003, 1.090)],
                     [0.132, 0.130, 0.128], [0.162, 0.159, 0.156], segs=18, closed=False,
                     theta_start=-1.82, theta_end=1.82, cap_start=False, cap_end=False,
                     uv_repeat=(2.0, 0.25))
    objs.append(_shell('plackart_waist_trim', d, 'av_brass', _rigid('spine_02'), SEGS,
                       subsurf=1, solidify=0.004, bevel=(0.0015, 1), smooth=0))

    # Breastplate heraldic brass star medallion (crisp 8-point gothic star)
    star_front = []
    star_back = []
    for k in range(16):
        th = TAU * k / 16
        r = 0.046 if k % 2 == 0 else 0.020
        star_front.append(V(r * math.cos(th), -0.198, 1.415 + r * 1.12 * math.sin(th)))
        star_back.append(V(r * 1.28 * math.cos(th), -0.170, 1.415 + r * 1.12 * 1.28 * math.sin(th)))
    # centre vertices front/back
    cf = V(0, -0.208, 1.415)
    cb = V(0, -0.165, 1.415)
    verts_m = [cf, cb] + star_front + star_back
    faces_m = []
    fuv_m = []
    for k in range(16):
        k2 = (k + 1) % 16
        a_f = 2 + k
        b_f = 2 + k2
        a_b = 2 + 16 + k
        b_b = 2 + 16 + k2
        faces_m.append((0, a_f, b_f))
        fuv_m.append(((0.5, 0.5), (0.5 + 0.4 * math.cos(TAU * k / 16), 0.5 + 0.4 * math.sin(TAU * k / 16)),
                      (0.5 + 0.4 * math.cos(TAU * k2 / 16), 0.5 + 0.4 * math.sin(TAU * k2 / 16))))
        faces_m.append((1, b_b, a_b))
        fuv_m.append(((0.5, 0.5), (0.5 + 0.35 * math.cos(TAU * k2 / 16), 0.5 + 0.35 * math.sin(TAU * k2 / 16)),
                      (0.5 + 0.35 * math.cos(TAU * k / 16), 0.5 + 0.35 * math.sin(TAU * k / 16))))
        faces_m.append((a_f, a_b, b_b, b_f))
        fuv_m.append(((0.0, 0.0), (1.0, 0.0), (1.0, 0.3), (0.0, 0.3)))
    d = {'verts': verts_m, 'faces': faces_m, 'face_uvs': fuv_m}
    objs.append(_shell('chest_medallion', d, 'av_brass', _rigid('chest'), SEGS, subsurf=0, bevel=(0.0015, 1), smooth=0))

    # Back spine ridge trim (brass)
    d = ag.ring_loft([(0, 0.156, 1.16), (0, 0.172, 1.26), (0, 0.178, 1.38), (0, 0.166, 1.49)],
                     [0.016, 0.020, 0.018, 0.013], [0.030, 0.034, 0.030, 0.022], segs=8,
                     ref_up=(0, -1, 0), closed=True, cap_start=True, cap_end=True, uv_repeat=(0.5, 1.5))
    objs.append(_shell('back_spine_trim', d, 'av_brass', _rigid('chest'), SEGS, subsurf=1, smooth=0))

    # Diagonal leather harness strap across the back
    d = ag.ring_loft(ag.sample_path([(0.15, 0.105, 1.50), (0.07, 0.158, 1.40), (0.0, 0.176, 1.30),
                                     (-0.08, 0.172, 1.20), (-0.145, 0.145, 1.11)], 10),
                     [0.012] * 10, [0.030] * 10, segs=8, ref_up=(0, 1, 0), closed=True,
                     cap_start=True, cap_end=True, uv_repeat=(0.5, 3.0))
    objs.append(_shell('back_harness_strap', d, 'av_leather', _rigid('chest'), SEGS, subsurf=1, smooth=0))

    # Empty back scabbard (diagonal on the back)
    d = ag.ring_loft([(-0.20, 0.175, 1.54), (-0.12, 0.20, 1.38), (0.02, 0.205, 1.17),
                      (0.13, 0.19, 1.0), (0.18, 0.18, 0.93)],
                     [0.034, 0.038, 0.038, 0.034, 0.02], [0.014, 0.016, 0.016, 0.015, 0.01],
                     segs=10, ref_up=(0, 1, 0), closed=True, cap_start=True, cap_end=True,
                     uv_repeat=(1.0, 2.0))
    objs.append(_shell('back_scabbard', d, 'av_leather', _rigid('chest'), SEGS, subsurf=1, smooth=0))

    # Gorget layers
    d = ag.ring_loft([(0, 0.006, 1.535), (0, 0.004, 1.57), (0, 0.002, 1.605)],
                     [0.150, 0.134, 0.116], [0.184, 0.162, 0.136], segs=17, closed=False,
                     theta_start=-2.45, theta_end=2.45, cap_start=False, cap_end=False,
                     mod=lambda th, u, i: 1.0 + 0.03 * math.cos(6 * th) + 0.04 * (1 - u),
                     uv_repeat=(1.5, 0.8))
    objs.append(_shell('gorget_lower', d, 'av_steel', _rigid('chest'), SEGS,
                       subsurf=1, solidify=0.012, bevel=(0.003, 2), smooth=0))
    d = ag.ring_loft([(0, 0.002, 1.575), (0, 0.0, 1.61), (0, 0.0, 1.642)],
                     [0.121, 0.112, 0.100], [0.148, 0.134, 0.114], segs=15, closed=False,
                     theta_start=-2.4, theta_end=2.4, cap_start=False, cap_end=False,
                     mod=lambda th, u, i: 1.0 + 0.025 * math.cos(6 * th),
                     uv_repeat=(1.5, 0.7))
    objs.append(_shell('gorget_upper', d, 'av_steel', _rigid('chest'), SEGS,
                       subsurf=1, solidify=0.010, bevel=(0.003, 2), smooth=0))
    # Gorget back collar guard
    d = ag.ring_loft([(0, 0.01, 1.545), (0, 0.018, 1.60), (0, 0.03, 1.655)],
                     [0.128, 0.126, 0.132], [0.155, 0.15, 0.14], segs=9, closed=False,
                     theta_start=math.pi - 0.95, theta_end=math.pi + 0.95, cap_start=False, cap_end=False,
                     uv_repeat=(0.8, 0.6))
    objs.append(_shell('gorget_back_guard', d, 'av_steel', _rigid('chest'), SEGS,
                       subsurf=1, solidify=0.010, bevel=(0.003, 2), smooth=0))
    # Brass trim band on upper gorget
    d = ag.torus_data((0, 0.0, 1.648), (0, 0, 1), 0.101, 0.116, 0.0065, major_segs=18, minor_segs=5,
                      e1=(0, -1, 0), uv_repeat=(2.0, 0.5))
    # torus is partial? full ring; gorget has front opening, keep full thin brass collar ring
    objs.append(_shell('gorget_brass_ring', d, 'av_brass', _rigid('chest'), SEGS,
                       subsurf=1, smooth=0))
    return objs


# ---------------------------------------------------------------- armor: helm


def _build_helm():
    objs = []
    # Pointed Gothic armet dome sweeping back into a sallet tail
    path = [(0, 0.010, 1.605), (0, 0.004, 1.66), (0, 0.0, 1.725), (0, 0.010, 1.785),
            (0, 0.030, 1.832), (0, 0.062, 1.855)]
    ra = [0.096, 0.110, 0.120, 0.112, 0.090, 0.040]
    rb = [0.092, 0.104, 0.112, 0.100, 0.076, 0.028]

    def dome_mod(th, u, i):
        ridge = ag.smoothstep(0.15, 0.75, u) * abs(math.cos(th)) ** 7
        return 1.0 + 0.07 * ridge

    d = ag.ring_loft(path, ra, rb, segs=15, closed=True, cap_start=True, cap_end=True,
                     mod=dome_mod, cap_bulge_start=0.01, cap_bulge_end=0.005, uv_repeat=(1.5, 1.5))
    objs.append(_shell('helm_dome', d, 'av_steel', _rigid('head'), SEGS, subsurf=1, smooth=0))

    # Upper visor (brow plate with sharp Gothic prow / beak)
    path = [(0, -0.002, 1.700), (0, -0.006, 1.722), (0, -0.002, 1.750), (0, 0.004, 1.778)]
    ra = [0.146, 0.168, 0.150, 0.124]
    rb = [0.108, 0.108, 0.098, 0.086]

    def visor_mod(th, u, i):
        return 1.0 + 0.26 * max(0.0, math.cos(th)) ** 6 * (0.65 + 0.35 * (1 - u))

    d = ag.ring_loft(path, ra, rb, segs=13, closed=False, theta_start=-1.16, theta_end=1.16,
                     cap_start=False, cap_end=False, mod=visor_mod, uv_repeat=(1.0, 0.5))
    objs.append(_shell('helm_visor_upper', d, 'av_steel', _rigid('head'), SEGS,
                       subsurf=1, solidify=0.012, bevel=(0.003, 1), smooth=0))

    # Lower visor / bevor projecting forward to a pointed chin guard
    path = [(0, 0.006, 1.606), (0, 0.0, 1.638), (0, -0.004, 1.666), (0, -0.004, 1.684)]
    ra = [0.104, 0.134, 0.158, 0.162]
    rb = [0.090, 0.098, 0.102, 0.104]
    d = ag.ring_loft(path, ra, rb, segs=13, closed=False, theta_start=-1.2, theta_end=1.2,
                     cap_start=False, cap_end=False, mod=visor_mod, uv_repeat=(1.0, 0.5))
    objs.append(_shell('helm_visor_lower', d, 'av_steel', _rigid('head'), SEGS,
                       subsurf=1, solidify=0.012, bevel=(0.003, 1), smooth=0))

    # Recessed dark face shadow behind the eye slit (between z 1.684 and 1.700)
    d = ag.ring_loft([(0, -0.002, 1.676), (0, -0.002, 1.708)], [0.134, 0.140], [0.094, 0.098],
                     segs=9, closed=False, theta_start=-1.02, theta_end=1.02,
                     cap_start=False, cap_end=False)
    objs.append(_shell('helm_visor_dark', d, 'av_leather', _rigid('head'), SEGS,
                       solidify=0.004, smooth=0))

    # Breath vents: three small horizontal dark slits on each side of the lower bevor
    for sgn in (-1.0, 1.0):
        for vi, zz in enumerate((1.634, 1.622, 1.610)):
            ang = sgn * (0.72 + 0.03 * vi)
            ra_v, rb_v = 0.148, 0.096
            px = rb_v * math.sin(ang) * 1.02
            py = -ra_v * math.cos(ang) * 1.10
            dx_v = 0.016
            path_v = [(px - dx_v * 0.5, py - 0.004, zz), (px, py - 0.006, zz), (px + dx_v * 0.5, py - 0.004, zz)]
            d = ag.ring_loft(path_v, [0.0028, 0.0036, 0.0028], [0.0028, 0.0036, 0.0028], segs=6,
                             ref_up=(0, -1, 0), closed=True, cap_start=True, cap_end=True)
            objs.append(_shell(f'helm_vent_{int(sgn)}_{vi}', d, 'av_leather', _rigid('head'), SEGS, smooth=0))

    # Cheek guards (left built, right mirrored)
    def cheek_data():
        return ag.ring_loft([(0, 0.006, 1.598), (0, 0.0, 1.658), (0, -0.006, 1.722)],
                            [0.100, 0.114, 0.110], [0.096, 0.108, 0.104], segs=8, closed=False,
                            theta_start=0.74, theta_end=1.98, cap_start=False, cap_end=False,
                            uv_repeat=(1.0, 0.8))

    dc = cheek_data()
    objs.append(_shell('helm_cheek_l', dc, 'av_steel', _rigid('head'), SEGS,
                       subsurf=1, solidify=0.010, bevel=(0.003, 1), smooth=0))
    objs.append(_shell('helm_cheek_r', ag.mirror_data(dc), 'av_steel', _rigid('head'), SEGS,
                       subsurf=1, solidify=0.010, bevel=(0.003, 1), smooth=0))
    for s, suffix in ((1.0, 'l'), (-1.0, 'r')):
        d = ag.ring_loft([(s * 0.104, -0.016, 1.650), (s * 0.116, -0.018, 1.650), (s * 0.122, -0.019, 1.650)],
                         [0.017, 0.017, 0.007], [0.017, 0.017, 0.007], segs=10, ref_up=(0, 0, 1),
                         closed=True, cap_start=True, cap_end=True)
        objs.append(_shell(f'helm_hinge_{suffix}', d, 'av_brass', _rigid('head'), SEGS, subsurf=1, smooth=0))

    # Brass brow fillet with small central crown peak
    d = ag.ring_loft([(0, 0.0, 1.756), (0, 0.002, 1.768), (0, 0.004, 1.780)],
                     [0.150, 0.146, 0.138], [0.108, 0.105, 0.100], segs=15, closed=False,
                     theta_start=-1.62, theta_end=1.62, cap_start=False, cap_end=False,
                     mod=lambda th, u, i: 1.0 + 0.09 * max(0.0, math.cos(th)) ** 10,
                     uv_repeat=(1.5, 0.3))
    objs.append(_shell('helm_brow_fillet', d, 'av_brass', _rigid('head'), SEGS,
                       subsurf=1, solidify=0.006, bevel=(0.002, 1), smooth=0))

    # Swept sagittal crest ridge (steel comb) over the crown
    crest_path = ag.sample_path([(0, -0.128, 1.752), (0, -0.07, 1.805), (0, 0.0, 1.834),
                                 (0, 0.07, 1.836), (0, 0.14, 1.806), (0, 0.195, 1.752)], 9)
    ra_c = ag.lerp_list([0.008, 0.012, 0.015, 0.017, 0.017, 0.015, 0.013, 0.011, 0.007], 9)
    rb_c = ag.lerp_list([0.010, 0.020, 0.028, 0.030, 0.029, 0.026, 0.022, 0.016, 0.008], 9)
    d = ag.ring_loft(crest_path, ra_c, rb_c, segs=8, ref_up=(1, 0, 0), closed=True,
                     cap_start=True, cap_end=True, uv_repeat=(0.4, 1.5),
                     mod=lambda th, u, i: 1.0 + 0.12 * math.cos(5 * th))
    objs.append(_shell('helm_crest_ridge', d, 'av_steel', _rigid('head'), SEGS, subsurf=1, smooth=0))

    # Sallet neck tail lame at the back
    d = ag.ring_loft([(0, 0.082, 1.575), (0, 0.10, 1.625), (0, 0.112, 1.675)],
                     [0.040, 0.036, 0.028], [0.100, 0.094, 0.082], segs=9, closed=False,
                     theta_start=math.pi - 1.15, theta_end=math.pi + 1.15, cap_start=False, cap_end=False,
                     uv_repeat=(1.0, 0.5))
    objs.append(_shell('helm_tail_lame', d, 'av_steel', _rigid('head'), SEGS,
                       subsurf=1, solidify=0.009, bevel=(0.003, 1), smooth=0))

    # Flowing horsehair crest plume sweeping back from the crown
    plume_path = ag.sample_path([(0, 0.01, 1.852), (0, 0.075, 1.856), (0, 0.165, 1.818),
                                 (0, 0.252, 1.745), (0, 0.328, 1.64), (0, 0.38, 1.51)], 12)
    ra_p = ag.lerp_list([0.012, 0.024, 0.034, 0.042, 0.046, 0.046, 0.042, 0.036, 0.030, 0.024, 0.015, 0.006], 12)
    rb_p = ag.lerp_list([0.036, 0.058, 0.074, 0.082, 0.082, 0.074, 0.064, 0.052, 0.042, 0.030, 0.020, 0.008], 12)
    d = ag.ring_loft(plume_path, ra_p, rb_p, segs=12, ref_up=(1, 0, 0), closed=True,
                     cap_start=True, cap_end=True, uv_repeat=(1.2, 2.2),
                     mod=lambda th, u, i: 1.0 + 0.14 * math.cos(6 * th + 0.6) + 0.05 * math.cos(3 * th))
    for v in d['verts']:
        if v.z > 1.878:
            v.z = 1.878
    objs.append(_shell('helm_plume', d, 'av_plume',
                       _smooth(['head', 'plume_01', 'plume_02', 'plume_03'], power=2.2, smooth=2),
                       SEGS, subsurf=1, smooth=2))
    return objs


# ---------------------------------------------------------------- arms & pauldrons


def _arm_axis_point(lm, t):
    return lm['shoulder'] + lm['upper_dir'] * t


def _theta_arc(path, ref_up, center_dir, coverage):
    th = ag.theta_of_dir(path, ref_up, center_dir)
    return th - coverage * 0.5, th + coverage * 0.5, th


def _build_arms(bp, lm):
    objs = []
    sh, el, wr = lm['shoulder'], lm['elbow'], lm['wrist']
    up_dir = lm['upper_dir']
    hd, pw = lm['hand_dir'], lm['palm_width']

    # ---- Pauldrons: layered curved lames draped over shoulder + upper arm
    def pauldron(scale=1.0, big=True):
        out = []
        center_up = V(0.35, 0.0, 1.0)
        ref_up = (0, -1, 0)
        # Lame 0: shoulder cop (partial dome shell wrapping top/outer shoulder)
        p0 = sh - up_dir * 0.05
        path0 = [p0, sh - up_dir * 0.015, sh + up_dir * 0.035, sh + up_dir * 0.082]
        ra0 = [r * scale for r in (0.062, 0.094, 0.112, 0.116)]
        rb0 = [r * scale for r in (0.070, 0.102, 0.120, 0.124)]
        th0, th1, thc = _theta_arc(path0, ref_up, center_up, 4.25)
        d = ag.ring_loft(path0, ra0, rb0, segs=13, ref_up=ref_up, closed=False,
                         theta_start=th0, theta_end=th1, cap_start=False, cap_end=False,
                         mod=lambda th, u, i, thc=thc: 1.0 + 0.03 * math.cos(7 * th) +
                         0.085 * max(0.0, math.cos(th - thc)) ** 8 * (0.4 + 0.6 * u),
                         uv_repeat=(1.2, 0.8))
        out.append(('pauldron_cop', d, 0, thc, path0, 0.0))
        if big:
            lames = [(0.058, 0.148, [0.104, 0.120, 0.128], 4.25),
                     (0.132, 0.232, [0.120, 0.122, 0.106], 3.95)]
        else:
            lames = [(0.058, 0.138, [0.090, 0.104, 0.110], 4.05),
                     (0.125, 0.212, [0.104, 0.106, 0.092], 3.75)]
        for li, (t0, t1, radii, cov) in enumerate(lames):
            path = [sh + up_dir * t0, sh + up_dir * ((2 * t0 + t1) / 3.0),
                    sh + up_dir * ((t0 + 2 * t1) / 3.0), sh + up_dir * t1]
            ra = [r * scale for r in ag.lerp_list(radii, 4)]
            rb = [r * scale * 1.06 for r in ag.lerp_list(radii, 4)]
            th0, th1, thc = _theta_arc(path, ref_up, V(0.5, 0.0, 0.87), cov)
            d = ag.ring_loft(path, ra, rb, segs=11, ref_up=ref_up, closed=False,
                             theta_start=th0, theta_end=th1, cap_start=False, cap_end=False,
                             mod=lambda th, u, i, thc=thc: 1.0 + 0.03 * math.cos(7 * th) +
                             0.06 * max(0.0, math.cos(th - thc)) ** 8 + 0.02 * math.cos(th * 3 + u * 3),
                             uv_repeat=(1.2, 0.7))
            # pointed / scalloped lower rim: extend the centre vertices of last ring
            cols_l = d['cols']
            rows_l = d['rows']
            for j in range(cols_l):
                tt = j / max(cols_l - 1, 1)
                d['verts'][(rows_l - 1) * cols_l + j] = d['verts'][(rows_l - 1) * cols_l + j] + up_dir * (0.028 * math.sin(math.pi * tt) ** 1.5)
            out.append((f'pauldron_lame_{li + 1}', d, 1, thc, path, 0.0))
        if big:
            # Gothic haute-piece: swept ridge plate over the outer top of the pauldron
            hp_path = ag.sample_path([(0.315, -0.075, 1.565), (0.342, -0.032, 1.600),
                                      (0.356, 0.022, 1.612), (0.348, 0.075, 1.598),
                                      (0.322, 0.108, 1.572)], 8)
            ha = ag.lerp_list([0.010, 0.011, 0.012, 0.012, 0.012, 0.011, 0.010, 0.007], 8)
            hb = ag.lerp_list([0.020, 0.034, 0.044, 0.048, 0.046, 0.038, 0.028, 0.012], 8)
            d = ag.ring_loft(hp_path, ha, hb, segs=8, ref_up=(1, 0, 0), closed=True,
                             cap_start=True, cap_end=True, uv_repeat=(0.4, 1.0),
                             mod=lambda th, u, i: 1.0 + 0.10 * math.cos(4 * th))
            out.append(('pauldron_haute_piece', d, 2, 0.0, None, 0.0))
        return out

    for nm, data, kind, thc, path_info, _ in pauldron(1.0, True):
        if kind == 1:
            objs.append(_shell(f'{nm}_l', data, 'av_steel', _rigid('upper_arm_l'), SEGS,
                               subsurf=1, solidify=0.011, bevel=(0.003, 1), smooth=0))
        elif kind == 0:
            objs.append(_shell(f'{nm}_l', data, 'av_steel', _rigid('upper_arm_l'), SEGS,
                               subsurf=1, solidify=0.012, bevel=(0.003, 1), smooth=0))
        else:
            objs.append(_shell(f'{nm}_l', data, 'av_steel', _rigid('upper_arm_l'), SEGS,
                               subsurf=1, smooth=0))

    # brass piping following the rim of each left pauldron lame
    for nm, data, kind, thc, path_info, _ in pauldron(1.0, True):
        if kind == 1:
            dp = ag.rim_piping_data(data, rim='last', tube_r=0.0065, tube_segs=6)
            objs.append(_shell(f'{nm}_piping_l', dp, 'av_brass', _rigid('upper_arm_l'), SEGS, subsurf=0, smooth=0))

    # ---- Right pauldron (smaller, 2 lames, mirrored)
    for nm, data, kind, thc, path_info, _ in pauldron(0.86, False):
        dm = ag.mirror_data(data)
        if kind == 2:
            objs.append(_shell(f'{nm}_r', dm, 'av_steel', _rigid('upper_arm_r'), SEGS,
                               subsurf=1, smooth=0))
        else:
            objs.append(_shell(f'{nm}_r', dm, 'av_steel', _rigid('upper_arm_r'), SEGS,
                               subsurf=1, solidify=0.011, bevel=(0.003, 1), smooth=0))

    for nm, data, kind, thc, path_info, _ in pauldron(0.86, False):
        if kind == 1:
            dp = ag.mirror_data(ag.rim_piping_data(data, rim='last', tube_r=0.006, tube_segs=6))
            objs.append(_shell(f'{nm}_piping_r', dp, 'av_brass', _rigid('upper_arm_r'), SEGS, subsurf=0, smooth=0))

    # ---- Elbow couters + vambraces + gauntlets (left, then mirrored)
    fore_axis = (wr - el).normalized()

    def elbow_couter():
        out = []
        path = [el - fore_axis * 0.055, el - fore_axis * 0.015, el + fore_axis * 0.03,
                el + fore_axis * 0.075]
        ra = [0.060, 0.084, 0.080, 0.062]
        rb = [0.060, 0.084, 0.080, 0.062]
        center_dir = V(0.55, 0.80, 0.18)
        th0, th1, thc = _theta_arc(path, (0, -1, 0), center_dir, 3.5)
        d = ag.ring_loft(path, ra, rb, segs=11, ref_up=(0, -1, 0), closed=False,
                         theta_start=th0, theta_end=th1, cap_start=False, cap_end=False,
                         mod=lambda th, u, i: 1.0 + 0.13 * max(0.0, math.cos(th - thc)) ** 8 +
                         0.03 * math.cos(6 * th), uv_repeat=(1.0, 0.8))
        out.append(('couter_cop', d, True))
        # outer fan wing plate
        path2 = [el + fore_axis * (-0.01), el + fore_axis * 0.025, el + fore_axis * 0.06]
        th0b, th1b, thcb = _theta_arc(path2, (0, -1, 0), V(0.85, 0.4, 0.3), 1.7)
        d2 = ag.ring_loft(path2, [0.070, 0.092, 0.078], [0.070, 0.092, 0.078], segs=7,
                          ref_up=(0, -1, 0), closed=False, theta_start=th0b, theta_end=th1b,
                          cap_start=False, cap_end=False,
                          mod=lambda th, u, i, thcb=thcb: 1.0 + 0.15 * max(0.0, math.cos(th - thcb)) ** 6 +
                          0.03 * math.cos(5 * th), uv_repeat=(0.8, 0.6))
        out.append(('couter_wing', d2, True))
        return out

    for nm, data, is_plate in elbow_couter():
        objs.append(_shell(f'{nm}_l', data, 'av_steel', _rigid('forearm_l'), SEGS,
                           subsurf=1, solidify=0.011, bevel=(0.003, 2), smooth=0))
        objs.append(_shell(f'{nm}_r', ag.mirror_data(data), 'av_steel', _rigid('forearm_r'), SEGS,
                           subsurf=1, solidify=0.011, bevel=(0.003, 2), smooth=0))
    # brass couter rim band (around elbow outer)
    path_c = [el - fore_axis * 0.045, el - fore_axis * 0.033, el - fore_axis * 0.021]
    th0, th1, thc = _theta_arc(path_c, (0, -1, 0), V(0.55, 0.80, 0.18), 3.5)
    d = ag.ring_loft(path_c, [0.070, 0.074, 0.070], [0.070, 0.074, 0.070], segs=11,
                     ref_up=(0, -1, 0), closed=False, theta_start=th0, theta_end=th1,
                     cap_start=False, cap_end=False, uv_repeat=(1.0, 0.15))
    objs.append(_shell('couter_trim_l', d, 'av_brass', _rigid('forearm_l'), SEGS,
                       subsurf=1, solidify=0.005, bevel=(0.0015, 1), smooth=0))
    objs.append(_shell('couter_trim_r', ag.mirror_data(d), 'av_brass', _rigid('forearm_r'), SEGS,
                       subsurf=1, solidify=0.005, bevel=(0.0015, 1), smooth=0))

    def vambrace():
        out = []
        # ordered wrist -> elbow (T up-inward)
        path = [wr - fore_axis * 0.01, el.lerp(wr, 0.72), el.lerp(wr, 0.42), el.lerp(wr, 0.14)]
        ra = [0.046, 0.056, 0.064, 0.063]
        rb = [0.044, 0.058, 0.070, 0.069]
        avoid = V(-0.55, 0.55, -0.62)
        th_gap = ag.theta_of_dir(path, (0, -1, 0), avoid)
        th0 = th_gap + 0.42
        th1 = th_gap + TAU - 0.42
        thc = ag.theta_of_dir(path, (0, -1, 0), V(0.55, 0.0, 0.82))
        d = ag.ring_loft(path, ra, rb, segs=13, ref_up=(0, -1, 0), closed=False,
                         theta_start=th0, theta_end=th1, cap_start=False, cap_end=False,
                         mod=lambda th, u, i, thc=thc: 1.0 + 0.035 * math.cos(6 * th) +
                         0.065 * max(0.0, math.cos(th - thc)) ** 8, uv_repeat=(1.2, 0.9))
        out.append(('vambrace_plate', d, 0.011))
        out.append(('vambrace_pipe_wrist', ag.rim_piping_data(d, rim='first', tube_r=0.0055, tube_segs=6), None))
        out.append(('vambrace_pipe_elbow', ag.rim_piping_data(d, rim='last', tube_r=0.0060, tube_segs=6), None))
        return out

    for nm, data, thick in vambrace():
        if thick is None:
            objs.append(_shell(f'{nm}_l', data, 'av_brass', _rigid('forearm_l'), SEGS, subsurf=0, smooth=0))
            objs.append(_shell(f'{nm}_r', ag.mirror_data(data), 'av_brass', _rigid('forearm_r'), SEGS, subsurf=0, smooth=0))
        else:
            objs.append(_shell(f'{nm}_l', data, 'av_steel', _rigid('forearm_l'), SEGS,
                               subsurf=1, solidify=thick, bevel=(0.002, 1), smooth=0))
            objs.append(_shell(f'{nm}_r', ag.mirror_data(data), 'av_steel', _rigid('forearm_r'), SEGS,
                               subsurf=1, solidify=thick, bevel=(0.002, 1), smooth=0))

    # ---- Gauntlets
    digits = _finger_landmarks(lm)

    def gauntlet_meshes():
        out = []
        # Palm underglove (closed flattened loft from wrist to knuckles)
        ppath = [wr + hd * 0.0, wr + hd * 0.045, wr + hd * 0.095, wr + hd * 0.125]
        d = ag.ring_loft(ppath, [0.030, 0.034, 0.032, 0.026], [0.044, 0.050, 0.052, 0.046],
                         segs=10, ref_up=(0, -1, 0), closed=True, cap_start=True, cap_end=True,
                         uv_repeat=(1.0, 1.0))
        out.append(('gauntlet_palm', d, 'av_leather', 0.0, False))
        # Back-of-hand plate over dorsal side (+pw)
        hpath = [wr - hd * 0.02, wr + hd * 0.03, wr + hd * 0.08, wr + hd * 0.125]
        th_pw = ag.theta_of_dir(hpath, (0, -1, 0), pw)
        th0 = th_pw - 1.65
        th1 = th_pw + 1.65
        d = ag.ring_loft(hpath, [0.035, 0.040, 0.040, 0.032], [0.052, 0.059, 0.060, 0.050],
                         segs=11, ref_up=(0, -1, 0), closed=False, theta_start=th0, theta_end=th1,
                         cap_start=False, cap_end=False,
                         mod=lambda th, u, i, th_pw=th_pw: 1.0 + 0.03 * math.cos(5 * th) +
                         0.07 * max(0.0, math.cos(th - th_pw)) ** 6 * ag.smoothstep(0.45, 0.95, u) +
                         0.05 * math.exp(-((u - 0.85) / 0.1) ** 2), uv_repeat=(1.0, 0.8))
        out.append(('gauntlet_backplate', d, 'av_steel', 0.010, True))
        # Knuckle ridge bar (brass)
        kpath = [lm['knuckle'] - pw * 0.030 + hd * 0.010, lm['knuckle'] + hd * 0.014,
                 lm['knuckle'] + pw * 0.030 + hd * 0.010]
        d = ag.ring_loft(kpath, [0.011, 0.013, 0.011], [0.011, 0.013, 0.011], segs=7,
                         ref_up=(0, -1, 0), closed=True, cap_start=True, cap_end=True, uv_repeat=(1.0, 0.3))
        out.append(('gauntlet_knuckle', d, 'av_brass', 0.0, False))
        # Cuff plate at wrist
        cpath = [wr - hd * 0.065, wr - hd * 0.035, wr - hd * 0.005, wr + hd * 0.015]
        avoid = -pw
        th_gap = ag.theta_of_dir(cpath, (0, -1, 0), avoid)
        th0c, th1c = th_gap + 0.36, th_gap + TAU - 0.36
        d = ag.ring_loft(cpath, [0.050, 0.056, 0.053, 0.048], [0.056, 0.064, 0.060, 0.054],
                         segs=11, ref_up=(0, -1, 0), closed=False, theta_start=th0c, theta_end=th1c,
                         cap_start=False, cap_end=False,
                         mod=lambda th, u, i: 1.0 + 0.03 * math.cos(5 * th) + 0.04 * (1 - u),
                         uv_repeat=(1.0, 0.5))
        out.append(('gauntlet_cuff', d, 'av_steel', 0.009, True))
        return out

    for nm, data, mat, thick, is_plate in gauntlet_meshes():
        kw = dict(subsurf=1, smooth=0)
        if is_plate:
            kw.update(solidify=thick, bevel=(0.0025, 2))
        objs.append(_shell(f'{nm}_l', data, mat, _rigid('hand_l'), SEGS, **kw))
        objs.append(_shell(f'{nm}_r', ag.mirror_data(data), mat, _rigid('hand_r'), SEGS, **kw))

    # Digit phalanx plates (rigid 1.0 to each finger bone)
    for s, suffix in ((1.0, 'l'), (-1.0, 'r')):
        for dname, (p0, p1, p2) in digits.items():
            for seg_i, (a, b, r0, r1) in enumerate(((p0, p1, 0.0135, 0.0115), (p1, p2, 0.0115, 0.0080))):
                a = V(a.x * s, a.y, a.z)
                b = V(b.x * s, b.y, b.z)
                dirv = (b - a).normalized()
                start = a - dirv * 0.004
                path = [start, a.lerp(b, 0.5), b]
                d = ag.ring_loft(path, [r0, r0 * 1.04, r1], [r0 * 1.05, r0 * 1.08, r1 * 1.04], segs=7,
                                 ref_up=(0, -1, 0), closed=True, cap_start=True, cap_end=True,
                                 cap_bulge_start=0.008, cap_bulge_end=0.006,
                                 mod=lambda th, u, i: 1.0 + 0.08 * math.cos(2 * th + 0.5),
                                 uv_repeat=(0.8, 0.5))
                bone = f'{dname}_0{seg_i + 1}_{suffix}'
                objs.append(_shell(f'finger_{bone}', d, 'av_steel', _rigid(bone), SEGS, subsurf=1, smooth=0))
    return objs


# ---------------------------------------------------------------- belt, tassets, legs, feet


def _build_lower_body(bp, lm):
    P = bp['proportions']
    objs = []
    hips = lm['hip']
    knee = lm['knee']
    ankle = lm['ankle']

    # Wide leather waist belt (solidified band)
    d = ag.ring_loft([(0, 0.014, 1.055), (0, 0.012, 1.10), (0, 0.010, 1.145)],
                     [0.120, 0.123, 0.118], [0.170, 0.174, 0.168], segs=20, closed=True,
                     cap_start=False, cap_end=False,
                     mod=lambda th, u, i: 1.0 + 0.012 * math.cos(14 * th), uv_repeat=(2.0, 0.4))
    objs.append(_shell('waist_belt', d, 'av_leather', _rigid('pelvis'), SEGS,
                       solidify=0.012, bevel=(0.002, 1), subsurf=1, smooth=0))
    # Belt buckle: brass oval ring + prong + plate
    d = ag.torus_data((0, -0.144, 1.10), (0, -1, 0), 0.036, 0.046, 0.009, major_segs=16, minor_segs=6,
                      e1=(1, 0, 0), uv_repeat=(1.5, 0.5))
    objs.append(_shell('belt_buckle_ring', d, 'av_brass', _rigid('pelvis'), SEGS, subsurf=1, smooth=0))
    d = ag.ring_loft([(0, -0.155, 1.145), (0, -0.162, 1.10), (0, -0.155, 1.055)],
                     [0.010, 0.012, 0.010], [0.014, 0.016, 0.014], segs=8, closed=True,
                     cap_start=True, cap_end=True, uv_repeat=(0.4, 0.6))
    objs.append(_shell('belt_buckle_prong', d, 'av_brass', _rigid('pelvis'), SEGS, subsurf=1, smooth=0))
    d = ag.ring_loft([(0, -0.140, 1.084), (0, -0.146, 1.10), (0, -0.140, 1.116)],
                     [0.018, 0.022, 0.018], [0.042, 0.048, 0.042], segs=10, closed=True,
                     cap_start=True, cap_end=True, mod=lambda th, u, i: 1.0 + 0.10 * math.cos(6 * th),
                     cap_bulge_start=0.003, cap_bulge_end=0.003, uv_repeat=(0.8, 0.4))
    objs.append(_shell('belt_buckle_plate', d, 'av_brass', _rigid('pelvis'), SEGS, subsurf=1, smooth=0))
    # Belt pouch on right hip
    d = ag.ring_loft([(-0.175, 0.03, 1.02), (-0.19, 0.035, 1.075), (-0.178, 0.03, 1.12)],
                     [0.045, 0.050, 0.032], [0.030, 0.034, 0.024], segs=10, closed=True,
                     cap_start=True, cap_end=True, cap_bulge_start=0.016, cap_bulge_end=0.008,
                     uv_repeat=(0.8, 0.6))
    objs.append(_shell('belt_pouch', d, 'av_leather', _rigid('pelvis'), SEGS, subsurf=1, smooth=0))

    # Articulated steel tassets (5 plates around torso, pointed bottoms, brass hem trim)
    tasset_specs = [
        ('tasset_front_l', 0.44, 0.92), ('tasset_front_r', -0.44, 0.92),
        ('tasset_side_l', 1.52, 0.88), ('tasset_side_r', -1.52, 0.88),
        ('tasset_back', math.pi, 1.15),
    ]
    for nm, center, cov in tasset_specs:
        path = [(0, 0.008, 0.835), (0, 0.006, 0.94), (0, 0.004, 1.06)]
        ra = [0.162, 0.148, 0.130]
        rb = [0.220, 0.202, 0.182]
        th0, th1 = center - cov * 0.5, center + cov * 0.5
        segs = 9
        d = ag.ring_loft(path, ra, rb, segs=segs, closed=False, theta_start=th0, theta_end=th1,
                         cap_start=False, cap_end=False,
                         mod=lambda th, u, i: 1.0 + 0.022 * math.cos(9 * th) + 0.03 * (1 - u),
                         uv_repeat=(1.0, 0.8))
        # pointed bottom: push center of bottom row downward
        cols_t = d['cols']
        for j in range(cols_t):
            t = j / (cols_t - 1)
            d['verts'][j].z -= 0.048 * (math.sin(math.pi * t) ** 1.6)
        objs.append(_shell(nm, d, 'av_steel', _rigid('pelvis'), SEGS,
                           subsurf=1, solidify=0.012, bevel=(0.003, 1), smooth=0))
        # brass piping along the pointed bottom rim
        dp = ag.rim_piping_data(d, rim='first', tube_r=0.006, tube_segs=6)
        objs.append(_shell(nm + '_trim', dp, 'av_brass', _rigid('pelvis'), SEGS, subsurf=0, smooth=0))

    # ---- Legs (left built, right mirrored)
    def cuisse_plate():
        path = [knee + V(0.002, 0.005, 0.01), knee.lerp(hips, 0.28), knee.lerp(hips, 0.58),
                knee.lerp(hips, 0.85), hips + V(0.0, 0.0, 0.012)]
        ra = [0.076, 0.088, 0.098, 0.104, 0.098]
        rb = [0.066, 0.078, 0.088, 0.095, 0.090]
        center = V(0.45, -0.70, 0.30)
        th0, th1, thc = _theta_arc(path, (0, -1, 0), center, 2.5)
        d = ag.ring_loft(path, ra, rb, segs=11, ref_up=(0, -1, 0), closed=False,
                         theta_start=th0, theta_end=th1, cap_start=False, cap_end=False,
                         mod=lambda th, u, i, thc=thc: 1.0 + 0.03 * math.cos(6 * th) +
                         0.065 * max(0.0, math.cos(th - thc)) ** 8, uv_repeat=(1.1, 1.1))
        return d, th0, th1

    d, th0, th1 = cuisse_plate()
    objs.append(_shell('cuisse_l', d, 'av_steel', _rigid('thigh_l'), SEGS,
                       subsurf=1, solidify=0.012, bevel=(0.003, 1), smooth=0))
    objs.append(_shell('cuisse_r', ag.mirror_data(d), 'av_steel', _rigid('thigh_r'), SEGS,
                       subsurf=1, solidify=0.012, bevel=(0.003, 1), smooth=0))
    dp = ag.rim_piping_data(d, rim='last', tube_r=0.006, tube_segs=6)
    objs.append(_shell('cuisse_band_l', dp, 'av_brass', _rigid('thigh_l'), SEGS, subsurf=0, smooth=0))
    objs.append(_shell('cuisse_band_r', ag.mirror_data(dp), 'av_brass', _rigid('thigh_r'), SEGS, subsurf=0, smooth=0))

    # Poleyns (knee cops with pointed ridge + side wings)
    def poleyn():
        out = []
        path = [knee + V(0, 0, -0.062), knee + V(0, -0.006, -0.02), knee + V(0, -0.004, 0.03),
                knee + V(0, 0, 0.072)]
        ra = [0.058, 0.083, 0.080, 0.058]
        rb = [0.056, 0.078, 0.075, 0.056]
        d = ag.ring_loft(path, ra, rb, segs=11, closed=False, theta_start=-1.12, theta_end=1.12,
                         cap_start=False, cap_end=False,
                         mod=lambda th, u, i: 1.0 + 0.16 * max(0.0, math.cos(th)) ** 10 +
                         0.035 * math.cos(4 * th), uv_repeat=(1.0, 0.8))
        out.append(('poleyn_cop', d, True, None))
        # side wings: swept lateral fan blades (outer larger, inner smaller)
        for wn, x0, x1, hw, hh in (('poleyn_wing_out', 0.080, 0.150, 0.048, 0.060),
                                   ('poleyn_wing_in', -0.074, -0.118, 0.033, 0.043)):
            wpath = [knee + V(x0, 0.008, 0.0), knee + V((x0 * 2 + x1) / 3.0, 0.0, 0.0),
                     knee + V((x0 + x1 * 2) / 3.0, -0.004, 0.0), knee + V(x1, -0.006, 0.0)]
            wpath = [V(knee.x + (p.x - knee.x), p.y, knee.z) for p in wpath]
            w_ra = ag.lerp_list([hw, hw * 1.05, hw * 0.72, hw * 0.14], 4)
            w_rb = ag.lerp_list([hh, hh * 1.04, hh * 0.70, hh * 0.14], 4)
            d = ag.ring_loft(wpath, w_rb, w_ra, segs=8, ref_up=(0, -1, 0), closed=True,
                             cap_start=True, cap_end=True, cap_bulge_start=0.008, cap_bulge_end=0.006,
                             mod=lambda th, u, i: 1.0 + 0.07 * math.cos(4 * th), uv_repeat=(0.6, 0.8))
            out.append((wn, d, False, None))
        return out

    for nm, data, is_plate, _ in poleyn():
        kw = dict(subsurf=1, smooth=0)
        if is_plate:
            kw.update(solidify=0.012, bevel=(0.003, 2))
        objs.append(_shell(f'{nm}_l', data, 'av_steel', _rigid('shin_l'), SEGS, **kw))
        objs.append(_shell(f'{nm}_r', ag.mirror_data(data), 'av_steel', _rigid('shin_r'), SEGS, **kw))
    # poleyn brass rim piping
    for nm, data, is_plate, _ in poleyn():
        if nm == 'poleyn_cop':
            dp = ag.rim_piping_data(data, rim='first', tube_r=0.006, tube_segs=6)
            objs.append(_shell('poleyn_trim_l', dp, 'av_brass', _rigid('shin_l'), SEGS, subsurf=0, smooth=0))
            objs.append(_shell('poleyn_trim_r', ag.mirror_data(dp), 'av_brass', _rigid('shin_r'), SEGS, subsurf=0, smooth=0))

    # Greaves (fluted steel shin plates wrapping 305 deg, gap at back)
    def greave():
        path = [ankle + V(0, -0.005, 0.02), ankle + V(0.002, -0.012, 0.10),
                ankle + V(0.001, -0.025, 0.22), knee + V(0.002, 0.008, -0.09),
                knee + V(0.0, 0.006, -0.025)]
        ra = [0.052, 0.062, 0.076, 0.078, 0.070]
        rb = [0.044, 0.053, 0.063, 0.065, 0.059]
        d = ag.ring_loft(path, ra, rb, segs=14, ref_up=(0, -1, 0), closed=False,
                         theta_start=math.pi + 0.28, theta_end=math.pi + TAU - 0.28,
                         cap_start=False, cap_end=False,
                         mod=lambda th, u, i: 1.0 + 0.03 * math.cos(6 * th) +
                         0.065 * max(0.0, math.cos(th)) ** 10 +
                         0.05 * math.exp(-((u - 0.55) / 0.25) ** 2) * max(0.0, -math.cos(th)) ** 3,
                         uv_repeat=(1.2, 1.3))
        return d

    d = greave()
    objs.append(_shell('greave_l', d, 'av_steel', _rigid('shin_l'), SEGS,
                       subsurf=1, solidify=0.012, bevel=(0.003, 2), smooth=0))
    objs.append(_shell('greave_r', ag.mirror_data(d), 'av_steel', _rigid('shin_r'), SEGS,
                       subsurf=1, solidify=0.012, bevel=(0.003, 2), smooth=0))
    # greave brass rim piping (ankle + knee)
    for bn, rim in (('greave_ankle_band', 'first'), ('greave_knee_band', 'last')):
        dp = ag.rim_piping_data(d, rim=rim, tube_r=0.0055, tube_segs=6)
        objs.append(_shell(f'{bn}_l', dp, 'av_brass', _rigid('shin_l'), SEGS, subsurf=0, smooth=0))
        objs.append(_shell(f'{bn}_r', ag.mirror_data(dp), 'av_brass', _rigid('shin_r'), SEGS, subsurf=0, smooth=0))

    # Sabatons (flat-soled armored boots planted on z=0)
    def foot_ring(y, cx, w, h, sole=0.0):
        return [
            V(cx - w, y, sole + 0.004), V(cx - w * 1.02, y, sole + h * 0.34),
            V(cx - w * 0.86, y, sole + h * 0.72), V(cx - w * 0.44, y, sole + h * 0.96),
            V(cx, y, sole + h), V(cx + w * 0.44, y, sole + h * 0.96),
            V(cx + w * 0.86, y, sole + h * 0.72), V(cx + w * 1.02, y, sole + h * 0.34),
            V(cx + w, y, sole + 0.004), V(cx + w * 0.5, y, sole), V(cx, y, sole),
            V(cx - w * 0.5, y, sole),
        ]

    cx = P['ankle_x'] + 0.005
    boot_rings = [
        foot_ring(0.100, cx, 0.028, 0.066),
        foot_ring(0.080, cx, 0.040, 0.112),
        foot_ring(0.025, cx, 0.054, 0.118),
        foot_ring(-0.03, cx, 0.060, 0.102),
        foot_ring(-0.078, cx, 0.064, 0.080),
        foot_ring(-0.108, cx, 0.062, 0.062),
    ]
    d = ag.loft_rings(boot_rings, closed_ring=True, cap_start=True, cap_end=True,
                      cap_bulge_start=0.012, cap_bulge_end=0.006, uv_repeat=(1.6, 1.2))
    objs.append(_shell('sabaton_boot_l', d, 'av_steel', _rigid('foot_l'), SEGS,
                       subsurf=1, bevel=(0.002, 1), smooth=0, shift_min_z=0.0))
    objs.append(_shell('sabaton_boot_r', ag.mirror_data(d), 'av_steel', _rigid('foot_r'), SEGS,
                       subsurf=1, bevel=(0.002, 1), smooth=0, shift_min_z=0.0))

    toe_rings = [
        foot_ring(-0.092, cx, 0.066, 0.072),
        foot_ring(-0.125, cx - 0.002, 0.064, 0.058),
        foot_ring(-0.16, cx - 0.003, 0.050, 0.040),
        foot_ring(-0.190, cx - 0.004, 0.028, 0.021),
        foot_ring(-0.212, cx - 0.004, 0.010, 0.007),
    ]
    d = ag.loft_rings(toe_rings, closed_ring=True, cap_start=True, cap_end=True,
                      cap_bulge_start=0.004, cap_bulge_end=0.010, uv_repeat=(1.4, 1.0))
    objs.append(_shell('sabaton_toe_l', d, 'av_steel', _rigid('toe_l'), SEGS,
                       subsurf=1, bevel=(0.002, 1), smooth=0, shift_min_z=0.0))
    objs.append(_shell('sabaton_toe_r', ag.mirror_data(d), 'av_steel', _rigid('toe_r'), SEGS,
                       subsurf=1, bevel=(0.002, 1), smooth=0, shift_min_z=0.0))
    # brass piping across the instep of the toe cap
    dt = ag.rim_piping_data(d, rim='first', tube_r=0.005, tube_segs=6)
    objs.append(_shell('sabaton_toe_rim_l', dt, 'av_brass', _rigid('toe_l'), SEGS, subsurf=0,
                       smooth=0, shift_min_z=0.0))
    objs.append(_shell('sabaton_toe_rim_r', ag.mirror_data(dt), 'av_brass', _rigid('toe_r'), SEGS, subsurf=0,
                       smooth=0, shift_min_z=0.0))
    d_ridge = ag.ring_loft([(cx, -0.118, 0.060), (cx - 0.002, -0.148, 0.046), (cx - 0.003, -0.185, 0.022),
                            (cx - 0.004, -0.209, 0.008)],
                           [0.004, 0.0045, 0.0035, 0.0015], [0.008, 0.009, 0.006, 0.002], segs=8,
                           ref_up=(0, 0, 1), closed=True, cap_start=True, cap_end=True, uv_repeat=(0.4, 0.8))
    objs.append(_shell('sabaton_toe_ridge_l', d_ridge, 'av_brass', _rigid('toe_l'), SEGS, subsurf=0,
                       smooth=0, shift_min_z=0.0))
    objs.append(_shell('sabaton_toe_ridge_r', ag.mirror_data(d_ridge), 'av_brass', _rigid('toe_r'), SEGS,
                       subsurf=0, smooth=0, shift_min_z=0.0))
    # ankle cuff + heel spur
    d = ag.ring_loft([(cx, 0.018, 0.10), (cx, 0.016, 0.135), (cx, 0.014, 0.17)],
                     [0.060, 0.066, 0.060], [0.058, 0.064, 0.058], segs=10, closed=False,
                     theta_start=-1.7, theta_end=1.7, cap_start=False, cap_end=False,
                     uv_repeat=(1.0, 0.4))
    objs.append(_shell('sabaton_ankle_l', d, 'av_steel', _rigid('foot_l'), SEGS,
                       subsurf=1, solidify=0.009, bevel=(0.002, 2), smooth=0))
    objs.append(_shell('sabaton_ankle_r', ag.mirror_data(d), 'av_steel', _rigid('foot_r'), SEGS,
                       subsurf=1, solidify=0.009, bevel=(0.002, 2), smooth=0))
    d = ag.ring_loft([(cx, 0.095, 0.075), (cx, 0.125, 0.062), (cx, 0.155, 0.035)],
                     [0.016, 0.014, 0.005], [0.022, 0.020, 0.008], segs=8, ref_up=(0, 0, 1),
                     closed=True, cap_start=True, cap_end=True, uv_repeat=(0.4, 0.5))
    objs.append(_shell('sabaton_spur_l', d, 'av_brass', _rigid('foot_l'), SEGS, subsurf=1, smooth=0))
    objs.append(_shell('sabaton_spur_r', ag.mirror_data(d), 'av_brass', _rigid('foot_r'), SEGS, subsurf=1, smooth=0))
    return objs


# ---------------------------------------------------------------- assembly


def build_warrior(bp):
    global SEGS
    ag.RING_SEG_SCALE = 0.56
    P = bp['proportions']
    lm = _compute_landmarks(bp)
    bone_specs = build_skeleton_specs(bp, lm)
    SEGS = {b['name']: (Vector(b['head']), Vector(b['tail'])) for b in bone_specs}

    arm_obj = ag.build_armature('AshenVanguard_Rig', bone_specs)

    parts = []
    parts += _build_organic(lm, P)
    parts += _build_cuirass(bp, lm)
    parts += _build_helm()
    parts += _build_arms(bp, lm)
    parts += _build_lower_body(bp, lm)

    mesh_obj = ag.join_objects(parts, 'AshenVanguard_Mesh')
    ag.bind_mesh_to_armature(mesh_obj, arm_obj)

    # Socket empties with extras.nocturne_socket = true
    sp = bp['socket_positions_blender']
    socket_parents = {
        'hand_r_grip': 'hand_r', 'hand_l_grip': 'hand_l', 'back_sheath': 'chest',
        'cape_pin_l': 'chest', 'cape_pin_r': 'chest',
    }
    sockets = {}
    for nm, parent in socket_parents.items():
        sockets[nm] = ag.add_socket_object(nm, parent, arm_obj, sp[nm])
    return {
        'mesh_obj': mesh_obj, 'arm_obj': arm_obj, 'sockets': sockets,
        'bone_names': [b['name'] for b in bone_specs], 'bone_specs': bone_specs,
        'landmarks': lm, 'parts': parts,
    }


# ---------------------------------------------------------------- greatsword


def build_sword(bp):
    """1.78 m dark-fantasy claymore along +Z in Blender local space."""
    S = bp['sword']
    bone_specs = [{'name': 'sword_root', 'head': (0, 0, 0), 'tail': (0, 0, 0.12), 'parent': None}]
    arm_obj = ag.build_armature('AshenGreatsword_Rig', bone_specs)
    segs = {'sword_root': (V(0, 0, 0), V(0, 0, 0.12))}
    parts = []
    grip_w = 'sword_root'

    # ---- Blade: 16-point fluted cross-section with deep central fuller
    def blade_ring(z, half_w, thick, fuller, tip_round=0.0):
        # Cross-section in XY plane, width along X, thickness along Y
        w = half_w
        t = thick * 0.5
        f = fuller  # 1 = full depth groove, 0 = flat ridge
        pts = [
            V(w, 0, z),                                   # right edge
            V(w * 0.62, t * 0.86, z),                     # upper right bevel
            V(w * 0.30, t, z),                            # upper ridge
            V(w * 0.20, t * (1 - 0.55 * f), z),           # fuller lip
            V(0.0, t * (1 - 0.70 * f), z),                # fuller center (groove)
            V(-w * 0.20, t * (1 - 0.55 * f), z),
            V(-w * 0.30, t, z),
            V(-w * 0.62, t * 0.86, z),
            V(-w, 0, z),
            V(-w * 0.62, -t * 0.86, z),
            V(-w * 0.30, -t, z),
            V(-w * 0.20, -t * (1 - 0.55 * f), z),
            V(0.0, -t * (1 - 0.70 * f), z),
            V(w * 0.20, -t * (1 - 0.55 * f), z),
            V(w * 0.30, -t, z),
            V(w * 0.62, -t * 0.86, z),
        ]
        return pts

    bw = S['blade_base_half_width_m']
    bt = S['blade_thickness_m']
    stations = [
        # z, half width, thickness, fuller strength
        (0.500, 0.045, bt, 0.0),
        (0.525, 0.046, bt, 0.0),
        (0.548, 0.045, bt, 0.0),   # notched ricasso narrow
        (0.556, 0.045, bt, 0.0),
        (0.572, 0.078, bt, 0.9),   # flare out to full blade width
        (0.640, 0.079, bt, 1.0),
        (0.820, 0.076, bt, 1.0),
        (1.05, 0.070, bt, 1.0),
        (1.26, 0.064, bt * 0.92, 0.75),
        (1.44, 0.058, bt * 0.82, 0.15),
        (1.58, 0.052, bt * 0.72, 0.0),
        (1.68, 0.043, bt * 0.62, 0.0),
        (1.74, 0.030, bt * 0.5, 0.0),
        (1.775, 0.012, bt * 0.34, 0.0),
    ]
    rings = [blade_ring(z, w, th, f) for z, w, th, f in stations]
    # battle nicks near the edges
    for idx, side in ((7, 1), (9, -1)):
        z = stations[idx][0]
        rings[idx][0].x -= 0.010 * side if side > 0 else 0.0
        if side < 0:
            rings[idx][8].x += 0.010
    d = ag.loft_rings(rings, closed_ring=True, cap_start=True, cap_end=True,
                      cap_bulge_start=0.006, cap_bulge_end=0.016, uv_repeat=(1.0, 3.0))
    parts.append(_shell('sword_blade', d, 'sword_steel', _rigid(grip_w), segs, subsurf=1, bevel=(0.002, 1), smooth=0))

    # ---- Crossguard: swept Gothic quillons (flattened lenticular loft across X)
    gpath = ag.sample_path([(-0.205, 0.0, 0.535), (-0.165, 0.0, 0.500), (-0.095, 0.0, 0.472),
                            (0.0, 0.0, 0.462), (0.095, 0.0, 0.472), (0.165, 0.0, 0.500),
                            (0.205, 0.0, 0.535)], 13)
    ga = ag.lerp_list([0.012, 0.022, 0.026, 0.028, 0.030, 0.032, 0.034, 0.032, 0.030, 0.028, 0.026, 0.022, 0.012], 13)
    gb = ag.lerp_list([0.012, 0.026, 0.028, 0.026, 0.024, 0.022, 0.022, 0.022, 0.024, 0.026, 0.028, 0.026, 0.012], 13)
    d = ag.ring_loft(gpath, gb, ga, segs=10, ref_up=(0, 0, 1), closed=True, cap_start=True,
                     cap_end=True, cap_bulge_start=0.022, cap_bulge_end=0.022,
                     mod=lambda th, u, i: 1.0 + 0.14 * math.cos(4 * th) + 0.05 * math.cos(2 * th),
                     uv_repeat=(1.0, 2.0))
    parts.append(_shell('sword_crossguard', d, 'sword_steel', _rigid(grip_w), segs, subsurf=1, smooth=0))
    # brass inlay block at guard center (both faces)
    d = ag.ring_loft([(0, -0.030, 0.466), (0, -0.02, 0.466), (0, 0.02, 0.466), (0, 0.030, 0.466)],
                     [0.062, 0.070, 0.070, 0.062], [0.046, 0.054, 0.054, 0.046], segs=10,
                     ref_up=(0, 0, 1), closed=True, cap_start=True, cap_end=True,
                     mod=lambda th, u, i: 1.0 + 0.10 * math.cos(4 * th), uv_repeat=(1.0, 0.8))
    parts.append(_shell('sword_guard_inlay', d, 'sword_brass', _rigid(grip_w), segs, subsurf=1, smooth=0))
    # brass quillon tip studs
    for sgn in (-1.0, 1.0):
        d = ag.ring_loft([(sgn * 0.200, 0, 0.535), (sgn * 0.214, 0, 0.545), (sgn * 0.226, 0, 0.552)],
                         [0.016, 0.016, 0.008], [0.016, 0.016, 0.008], segs=8, ref_up=(0, 1, 0),
                         closed=True, cap_start=True, cap_end=True)
        parts.append(_shell(f'sword_quillon_stud_{sgn:+.0f}', d, 'sword_brass', _rigid(grip_w), segs, subsurf=1, smooth=0))

    # ---- Grip (0.38 m leather-wrapped, barrel swell with cord grooves)
    grip_path = ag.sample_path([(0, 0, 0.070), (0, 0, 0.14), (0, 0, 0.25), (0, 0, 0.36), (0, 0, 0.445)], 11)
    gr = ag.lerp_list([0.0215, 0.0235, 0.0245, 0.0248, 0.0245, 0.0240, 0.0235, 0.0230, 0.0228, 0.0232, 0.0240], 11)
    d = ag.ring_loft(grip_path, gr, [r * 0.90 for r in gr], segs=12, ref_up=(0, 1, 0), closed=True,
                     cap_start=True, cap_end=True, mod=lambda th, u, i: 1.0 + 0.045 * math.cos(2 * th),
                     uv_repeat=(1.0, 2.5))
    parts.append(_shell('sword_grip', d, 'sword_leather', _rigid(grip_w), segs, subsurf=1, smooth=0))
    # brass ferrules top & bottom of grip
    for nm, z0 in (('sword_ferrule_upper', 0.432), ('sword_ferrule_lower', 0.072)):
        d = ag.ring_loft([(0, 0, z0), (0, 0, z0 + 0.008), (0, 0, z0 + 0.016)],
                         [0.0275, 0.0285, 0.0275], [0.0255, 0.0265, 0.0255], segs=12, ref_up=(0, 1, 0),
                         closed=True, cap_start=True, cap_end=True, uv_repeat=(1.0, 0.3))
        parts.append(_shell(nm, d, 'sword_brass', _rigid(grip_w), segs, subsurf=1, smooth=0))

    # ---- Faceted steel pommel (teardrop with brass ring + finial)
    p_path = [(0, 0, 0.006), (0, 0, 0.022), (0, 0, 0.042), (0, 0, 0.064), (0, 0, 0.078)]
    p_ra = [0.012, 0.030, 0.041, 0.037, 0.025]
    p_rb = [0.012, 0.034, 0.044, 0.040, 0.026]
    d = ag.ring_loft(p_path, p_ra, p_rb, segs=8, ref_up=(0, 1, 0), closed=True, cap_start=True,
                     cap_end=True, cap_bulge_start=0.014, cap_bulge_end=0.004,
                     mod=lambda th, u, i: 1.0 + 0.12 * math.cos(4 * th), uv_repeat=(0.8, 0.6))
    parts.append(_shell('sword_pommel', d, 'sword_steel', _rigid(grip_w), segs, subsurf=1, smooth=0))
    d = ag.torus_data((0, 0, 0.045), (0, 0, 1), 0.043, 0.046, 0.008, major_segs=16, minor_segs=6,
                      e1=(1, 0, 0), uv_repeat=(1.0, 0.4))
    parts.append(_shell('sword_pommel_ring', d, 'sword_brass', _rigid(grip_w), segs, subsurf=1, smooth=0))

    mesh_obj = ag.join_objects(parts, 'AshenGreatsword_Mesh')
    ag.bind_mesh_to_armature(mesh_obj, arm_obj)
    sockets = {}
    for nm, pos in S['socket_positions_blender'].items():
        sockets[nm] = ag.add_socket_object(nm, 'sword_root', arm_obj, pos)
    return {
        'mesh_obj': mesh_obj, 'arm_obj': arm_obj, 'sockets': sockets,
        'bone_names': ['sword_root'], 'bone_specs': bone_specs, 'parts': parts,
    }


# ---------------------------------------------------------------- cloak


def build_cloak(bp):
    C = bp['cloak']
    cols, rows = C['grid_cols'], C['grid_rows']
    top_w, hem_w = C['top_width_m'], C['hem_width_m']
    top_z, hem_z = C['top_z_m'], C['hem_z_m']
    top_y, hem_y = C['top_y_m'], C['hem_y_m']

    # Clasp positions in world (Blender)
    clasp_l = V(0.145, 0.145, 1.50)
    clasp_r = V(-0.145, 0.145, 1.50)
    bone_specs = [
        {'name': 'cloak_root_l', 'head': tuple(clasp_l), 'tail': tuple(clasp_l + V(0.0, 0.0, -0.15)), 'parent': None},
        {'name': 'cloak_root_r', 'head': tuple(clasp_r), 'tail': tuple(clasp_r + V(0.0, 0.0, -0.15)), 'parent': None},
    ]
    arm_obj = ag.build_armature('AshenCloak_Rig', bone_specs)
    segs = {b['name']: (Vector(b['head']), Vector(b['tail'])) for b in bone_specs}

    grid = []
    for r in range(rows):
        t = r / (rows - 1)
        # width grows smoother near top, flares at hem
        width = top_w * (1 - t) + hem_w * (t ** 1.35)
        # top row curves over the shoulders/clasp points
        z_base = top_z * (1 - t) + hem_z * t + 0.035 * math.sin(math.pi * t) * 0.4
        y_base = top_y + (hem_y - top_y) * (t ** 1.6)
        row = []
        for c in range(cols):
            s = c / (cols - 1) * 2.0 - 1.0  # -1..1
            x = s * width * 0.5
            # shoulder curve at top row, drape folds growing toward hem
            shoulder_drop = -0.035 * (abs(s) ** 2.2) * (1 - t) ** 2
            folds = (0.010 + 0.060 * t) * math.sin(s * 9.5 + 0.6 + 1.2 * t) \
                + (0.006 + 0.028 * t) * math.sin(s * 17.0 - 1.1 * t)
            # cloak hangs behind the back and sweeps slightly in the wind
            billow = 0.075 * math.sin(math.pi * t) * (0.4 + 0.6 * (1 - s * s)) + 0.04 * t * s
            y = y_base + folds + billow
            z = top_z + (z_base - top_z) + shoulder_drop
            # tattered hem notches on the last two rows
            if r == rows - 1:
                notch = 0.085 * (0.5 + 0.5 * math.sin(c * 2.3 + 0.7)) + 0.04 * (c % 3) / 2.0
                z += notch
            elif r == rows - 2:
                z += 0.03 * (0.5 + 0.5 * math.sin(c * 2.3 + 0.7))
            row.append(V(x, y, z))
        grid.append(row)

    verts = [p for row in grid for p in row]
    faces = []
    face_uvs = []
    for r in range(rows - 1):
        v0 = r / (rows - 1) * 1.6
        v1 = (r + 1) / (rows - 1) * 1.6
        for c in range(cols - 1):
            u0 = c / (cols - 1) * 1.4
            u1 = (c + 1) / (cols - 1) * 1.4
            a = r * cols + c
            b = r * cols + c + 1
            faces.append((a, b, b + cols, a + cols))
            face_uvs.append(((u0, v0), (u1, v0), (u1, v1), (u0, v1)))
    data = {'verts': verts, 'faces': faces, 'face_uvs': face_uvs}
    obj = ag.obj_from_loft('AshenCloak_Grid', data, mat='av_cloak')
    ag.finish_shell(obj, subsurf=0, solidify=C['thickness_m'], bevel=None)

    # Smooth normalized weights between the two clasp roots (top corners pinned 1.0)
    weights = []
    for v in obj.data.vertices:
        p = v.co
        t = max(0.0, min(1.0, (top_z + 0.05 - p.z) / (top_z + 0.05 - hem_z)))
        # horizontal blend across chest, sharpened near clasps
        xb = p.x / max(0.12, 0.22 + 0.15 * t)
        wl = 0.5 + 0.5 * math.tanh(xb * 1.6)
        # top anchor rows locked to clasp joints
        pin = max(0.0, 1.0 - t * 4.0)
        if pin > 0:
            lx = ag.smoothstep(0.02, 0.14, abs(p.x))
            side = 1.0 if p.x >= 0 else 0.0
            wl = wl * (1 - pin) + ((side if lx > 0 else wl) * pin)
        wl = max(0.0, min(1.0, wl))
        wr = 1.0 - wl
        weights.append({'cloak_root_l': wl, 'cloak_root_r': wr})
    groups = {}
    for vi, w in enumerate(weights):
        items = sorted(((k, val) for k, val in w.items() if val > 1e-4), key=lambda kv: -kv[1])[:4]
        tot = sum(val for _, val in items)
        for k, val in items:
            groups.setdefault(k, []).append((vi, val / tot))
    for bone, entries in groups.items():
        vg = obj.vertex_groups.new(name=bone)
        for vi, val in entries:
            vg.add([vi], val, 'REPLACE')
    ag.bind_mesh_to_armature(obj, arm_obj)
    sockets = {
        'cape_pin_l': ag.add_socket_object('cape_pin_l', 'cloak_root_l', arm_obj, clasp_l),
        'cape_pin_r': ag.add_socket_object('cape_pin_r', 'cloak_root_r', arm_obj, clasp_r),
    }
    return {
        'mesh_obj': obj, 'arm_obj': arm_obj, 'sockets': sockets,
        'bone_names': ['cloak_root_l', 'cloak_root_r'], 'bone_specs': bone_specs,
    }
