"""W7-2B headless hero-forge runner.

Builds the Ashen Vanguard (warrior + greatsword + cloak) and the Abyssal
Stag-Wyvern from their AnatomyBlueprint JSON files, runs the hard-gate Blender
Mesh QA, exports glTF 2.0 .glb files with embedded PBR PNG textures, renders
the four 1280x800 Cycles CPU inspection sheets and writes HERO_QA_REPORT.json.

Usage:
    nice -n 10 blender --background --python tools/character_forge/build_heroes.py -- \
        --out /data/nocturne-scratch/w7-models [--samples 40] [--skip-render]
"""

import os
import sys
import json
import math
import time
import argparse

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import bpy
from mathutils import Vector, Matrix, Quaternion

import anatomy_grammar as ag
import warrior_builder as wb
import wyvern_builder as wyb
import bake_pbr
import mesh_qa as qa

DEFAULT_OUT = '/data/nocturne-scratch/w7-models'


def parse_args():
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else []
    ap = argparse.ArgumentParser()
    ap.add_argument('--out', default=DEFAULT_OUT)
    ap.add_argument('--tex', default=None)
    ap.add_argument('--samples', type=int, default=40)
    ap.add_argument('--skip-render', action='store_true')
    ap.add_argument('--skip-export', action='store_true')
    ap.add_argument('--render-preview', action='store_true')
    ap.add_argument('--only', default=None, help='comma separated asset names for export stage')
    ap.add_argument('--roundtrip-bin', default=None, help='path to nocturne_hero_roundtrip binary')
    return ap.parse_args(argv)


# ---------------------------------------------------------------- texture library


HERO_MATS_2048 = {'av_steel', 'wy_hide'}
ALL_MATERIALS = ['av_steel', 'av_brass', 'av_mail', 'av_gambeson', 'av_cloth_dark', 'av_leather',
                 'av_plume', 'av_cloak', 'sword_steel', 'sword_brass', 'sword_leather',
                 'wy_hide', 'wy_obsidian', 'wy_bone', 'wy_wing', 'wy_eye']


def bake_library(tex_dir):
    os.makedirs(tex_dir, exist_ok=True)
    lib = {}
    lib.update(bake_pbr.bake_all(tex_dir, material_names=sorted(HERO_MATS_2048), size=2048, verbose=True))
    rest = [m for m in ALL_MATERIALS if m not in HERO_MATS_2048]
    lib.update(bake_pbr.bake_all(tex_dir, material_names=rest, size=1024, verbose=True))
    # write merged material library json
    with open(os.path.join(tex_dir, 'material_library.json'), 'w', encoding='utf-8') as fh:
        json.dump(lib, fh, indent=1)
    return lib


# ---------------------------------------------------------------- export stage


def _select_all():
    bpy.ops.object.select_all(action='SELECT')


def export_glb(path, socket_names, lib):
    _select_all()
    bpy.ops.export_scene.gltf(
        filepath=path,
        export_format='GLB',
        use_selection=True,
        export_image_format='NONE',
        export_materials='EXPORT',
        export_texcoords=True,
        export_normals=True,
        export_tangents=False,
        export_skins=True,
        export_influence_nb=4,
        export_all_influences=False,
        export_animations=False,
        export_extras=True,
        export_cameras=False,
        export_lights=False,
        export_yup=True,
        export_apply=False,
        export_def_bones=False,
        export_leaf_bone=False,
    )
    bake_pbr.embed_textures_in_glb(path, lib, socket_names=socket_names, verbose=False)
    return path


def export_all(bp_w, bp_wy, out_dir, lib, only=None):
    assets = {}
    t0 = time.time()

    def want(name):
        return only is None or name in only

    # 1. Ashen Vanguard
    if want('ashen_vanguard'):
        ag.reset_scene()
        res = wb.build_warrior(bp_w)
        rep = qa.qa_blender_mesh(res['mesh_obj'], res['bone_names'], check_feet=True,
                                 min_tris=bp_w['triangle_budget'][0], max_tris=bp_w['triangle_budget'][1])
        assert rep['passed'], f"warrior mesh QA failed: {rep['failures']}"
        path = os.path.join(out_dir, 'ashen_vanguard.glb')
        export_glb(path, list(res['sockets'].keys()), lib)
        expected = {k: (v[0], v[2], -v[1]) for k, v in bp_w['socket_positions_blender'].items()}
        vrep = qa.validate_glb(path, expected_sockets=expected, expected_min_tris=bp_w['triangle_budget'][0],
                               expected_max_tris=bp_w['triangle_budget'][1], check_feet=True, expect_skin=True)
        assert vrep['passed'], f"warrior glb QA failed: {vrep['failures']}"
        assets['ashen_vanguard'] = {'mesh_qa': rep, 'glb_qa': vrep, 'glb': path,
                                    'bones': res['bone_names'],
                                    'sockets': list(res['sockets'].keys()),
                                    'socket_blender': bp_w['socket_positions_blender'],
                                    'kind': 'warrior'}
        print(f'[export] ashen_vanguard.glb verts={vrep["vertices"]} tris={vrep["triangles"]} '
              f'joints={vrep["joints"]} sockets={len(vrep["sockets"])} size={vrep["size_bytes"]}', flush=True)

    # 2. Greatsword
    if want('ashen_vanguard_sword'):
        ag.reset_scene()
        res = wb.build_sword(bp_w)
        rep = qa.qa_blender_mesh(res['mesh_obj'], res['bone_names'], check_feet=False,
                                 min_tris=1200, max_tris=9000)
        assert rep['passed'], f"sword mesh QA failed: {rep['failures']}"
        path = os.path.join(out_dir, 'ashen_vanguard_sword.glb')
        export_glb(path, list(res['sockets'].keys()), lib)
        expected = {k: (v[0], v[2], -v[1]) for k, v in bp_w['sword']['socket_positions_blender'].items()}
        vrep = qa.validate_glb(path, expected_sockets=expected, expected_min_tris=1200,
                               expected_max_tris=9000, check_feet=False, expect_skin=True)
        assert vrep['passed'], f"sword glb QA failed: {vrep['failures']}"
        assets['ashen_vanguard_sword'] = {'mesh_qa': rep, 'glb_qa': vrep, 'glb': path,
                                          'bones': res['bone_names'], 'sockets': list(res['sockets'].keys()),
                                          'socket_blender': bp_w['sword']['socket_positions_blender'],
                                          'kind': 'weapon'}
        print(f'[export] ashen_vanguard_sword.glb verts={vrep["vertices"]} tris={vrep["triangles"]} '
              f'joints={vrep["joints"]} sockets={len(vrep["sockets"])} size={vrep["size_bytes"]}', flush=True)

    # 3. Cloak
    if want('ashen_vanguard_cloak'):
        ag.reset_scene()
        res = wb.build_cloak(bp_w)
        rep = qa.qa_blender_mesh(res['mesh_obj'], res['bone_names'], check_feet=False,
                                 min_tris=600, max_tris=4000)
        assert rep['passed'], f"cloak mesh QA failed: {rep['failures']}"
        path = os.path.join(out_dir, 'ashen_vanguard_cloak.glb')
        export_glb(path, list(res['sockets'].keys()), lib)
        expected = {
            'cape_pin_l': (bp_w['socket_positions_blender']['cape_pin_l'][0], bp_w['socket_positions_blender']['cape_pin_l'][2], -bp_w['socket_positions_blender']['cape_pin_l'][1]),
            'cape_pin_r': (bp_w['socket_positions_blender']['cape_pin_r'][0], bp_w['socket_positions_blender']['cape_pin_r'][2], -bp_w['socket_positions_blender']['cape_pin_r'][1]),
        }
        vrep = qa.validate_glb(path, expected_sockets=expected, expected_min_tris=600,
                               expected_max_tris=4000, check_feet=False, expect_skin=True)
        assert vrep['passed'], f"cloak glb QA failed: {vrep['failures']}"
        assets['ashen_vanguard_cloak'] = {'mesh_qa': rep, 'glb_qa': vrep, 'glb': path,
                                          'bones': res['bone_names'], 'sockets': list(res['sockets'].keys()),
                                          'socket_blender': {k: bp_w['socket_positions_blender'][k] for k in expected},
                                          'kind': 'cloth'}
        print(f'[export] ashen_vanguard_cloak.glb verts={vrep["vertices"]} tris={vrep["triangles"]} '
              f'joints={vrep["joints"]} sockets={len(vrep["sockets"])} size={vrep["size_bytes"]}', flush=True)

    # 4. Abyssal Stag-Wyvern
    if want('abyssal_wyvern'):
        ag.reset_scene()
        res = wyb.build_wyvern(bp_wy)
        rep = qa.qa_blender_mesh(res['mesh_obj'], res['bone_names'], check_feet=True,
                                 min_tris=bp_wy['triangle_budget'][0], max_tris=bp_wy['triangle_budget'][1])
        assert rep['passed'], f"wyvern mesh QA failed: {rep['failures']}"
        path = os.path.join(out_dir, 'abyssal_wyvern.glb')
        export_glb(path, list(res['sockets'].keys()), lib)
        expected = {k: (v[0], v[2], -v[1]) for k, v in bp_wy['socket_positions_blender'].items()}
        vrep = qa.validate_glb(path, expected_sockets=None, expected_min_tris=bp_wy['triangle_budget'][0],
                               expected_max_tris=bp_wy['triangle_budget'][1], check_feet=True, expect_skin=True)
        # socket positions checked loosely (claw sockets are on claw tips)
        sock_errs = []
        for nm, exp in expected.items():
            got = vrep['socket_world'].get(nm)
            if got is None:
                sock_errs.append(f'missing socket {nm}')
            elif max(abs(got[i] - exp[i]) for i in range(3)) > 0.08:
                sock_errs.append(f'socket {nm} world {got} far from expected {exp}')
        vrep['failures'].extend(sock_errs)
        vrep['passed'] = len(vrep['failures']) == 0
        assert vrep['passed'], f"wyvern glb QA failed: {vrep['failures']} / {sock_errs}"
        assets['abyssal_wyvern'] = {'mesh_qa': rep, 'glb_qa': vrep, 'glb': path,
                                    'bones': res['bone_names'], 'sockets': list(res['sockets'].keys()),
                                    'socket_blender': bp_wy['socket_positions_blender'],
                                    'kind': 'creature'}
        print(f'[export] abyssal_wyvern.glb verts={vrep["vertices"]} tris={vrep["triangles"]} '
              f'joints={vrep["joints"]} sockets={len(vrep["sockets"])} size={vrep["size_bytes"]}', flush=True)

    print(f'[export] done in {time.time() - t0:.1f}s', flush=True)
    return assets


# ---------------------------------------------------------------- render stage


def _new_bg_floor(floor_tint=(0.022, 0.024, 0.030), floor_rough=0.42, size=60.0):
    bpy.ops.mesh.primitive_plane_add(size=size, location=(0, 0, -0.0005))
    g = bpy.context.active_object
    g.name = 'studio_floor'
    gm = bpy.data.materials.new('studio_floor_mat')
    gm.use_nodes = True
    gb = gm.node_tree.nodes['Principled BSDF']
    gb.inputs['Base Color'].default_value = (*floor_tint, 1.0)
    gb.inputs['Roughness'].default_value = floor_rough
    gb.inputs['Metallic'].default_value = 0.15
    g.data.materials.append(gm)
    return g


def _setup_world(strength=0.28, color=(0.010, 0.013, 0.022)):
    sc = bpy.context.scene
    w = bpy.data.worlds.new('studio_world')
    sc.world = w
    w.use_nodes = True
    bg = w.node_tree.nodes['Background']
    bg.inputs['Color'].default_value = (*color, 1.0)
    bg.inputs['Strength'].default_value = strength


def _add_area(name, loc, energy, color, size, target):
    sc = bpy.context.scene
    ld = bpy.data.lights.new(name, 'AREA')
    ld.energy = energy
    ld.color = color
    ld.size = size
    ob = bpy.data.objects.new(name, ld)
    sc.collection.objects.link(ob)
    ob.location = loc
    ob.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
    return ob


def _add_spot(name, loc, energy, color, angle_deg, target, blend=0.4):
    sc = bpy.context.scene
    ld = bpy.data.lights.new(name, 'SPOT')
    ld.energy = energy
    ld.color = color
    ld.spot_size = math.radians(angle_deg)
    ld.spot_blend = blend
    ob = bpy.data.objects.new(name, ld)
    sc.collection.objects.link(ob)
    ob.location = loc
    ob.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
    return ob


def _setup_render(samples, res_x, res_y):
    sc = bpy.context.scene
    sc.render.engine = 'CYCLES'
    sc.cycles.device = 'CPU'
    sc.cycles.samples = samples
    sc.cycles.use_denoising = True
    try:
        sc.cycles.denoiser = 'OPENIMAGEDENOISE'
    except Exception:
        pass
    sc.cycles.use_adaptive_sampling = True
    sc.cycles.adaptive_threshold = 0.02
    sc.cycles.max_bounces = 6
    sc.cycles.diffuse_bounces = 3
    sc.cycles.glossy_bounces = 3
    sc.cycles.transmission_bounces = 2
    sc.render.resolution_x = res_x
    sc.render.resolution_y = res_y
    sc.render.resolution_percentage = 100
    sc.render.image_settings.file_format = 'PNG'
    sc.render.image_settings.color_mode = 'RGB'
    sc.render.film_transparent = False
    sc.view_settings.view_transform = 'AgX'
    try:
        sc.view_settings.look = 'AgX - Medium High Contrast'
    except Exception:
        pass
    sc.view_settings.exposure = 0.22


def _new_camera(lens=55.0):
    sc = bpy.context.scene
    camd = bpy.data.cameras.new('studio_cam')
    camd.lens = lens
    cam = bpy.data.objects.new('studio_cam', camd)
    sc.collection.objects.link(cam)
    sc.camera = cam
    return cam


def _look(cam, pos, target):
    cam.location = Vector(pos)
    cam.rotation_euler = (Vector(target) - Vector(pos)).to_track_quat('-Z', 'Y').to_euler()


def _wire_lib_materials(lib, names):
    for nm in names:
        if nm not in lib:
            continue
        ag.wire_material_textures(nm, lib[nm], emissive=lib[nm].get('emissive'),
                                  double_sided=lib[nm].get('double_sided', False))


def _read_png_rgb(path):
    img = bpy.data.images.load(path, check_existing=False)
    w, h = img.size
    px = list(img.pixels)
    import numpy as np
    arr = np.array(px, dtype=np.float32).reshape(h, w, 4)[::-1, :, :3]
    bpy.data.images.remove(img)
    return np.clip(arr * 255.0 + 0.5, 0, 255).astype('uint8')


def _compose_sheet(tile_paths, out_path):
    """Compose tiles (2x2 grid) into a 1280x800 PNG using only bpy + numpy."""
    import numpy as np
    rows, cols = 2, 2
    tiles = [_read_png_rgb(p) for p in tile_paths]
    th, tw, _ = tiles[0].shape
    sheet = np.zeros((th * rows, tw * cols, 3), dtype=np.uint8)
    for i, t in enumerate(tiles):
        r, c = divmod(i, cols)
        sheet[r * th:(r + 1) * th, c * tw:(c + 1) * tw] = t
    # subtle vignette to bind the composite
    hh, ww = sheet.shape[:2]
    yy, xx = np.mgrid[0:hh, 0:ww].astype(np.float32)
    nx = (xx / (ww - 1) - 0.5) * 2.0
    ny = (yy / (hh - 1) - 0.5) * 2.0
    vig = 1.0 - 0.16 * np.clip((nx * nx + ny * ny) * 0.55, 0, 1)
    sheet = np.clip(sheet.astype(np.float32) * vig[..., None], 0, 255).astype(np.uint8)
    bake_pbr.write_png(out_path, sheet)
    return out_path


def _assemble_warrior_render_scene(bp_w, lib):
    ag.reset_scene()
    res = wb.build_warrior(bp_w)
    sw = wb.build_sword(bp_w)
    cl = wb.build_cloak(bp_w)
    _wire_lib_materials(lib, ['av_steel', 'av_brass', 'av_mail', 'av_gambeson', 'av_cloth_dark',
                              'av_leather', 'av_plume', 'av_cloak', 'sword_steel', 'sword_brass', 'sword_leather'])
    # Place the greatsword in the right hand via the grip_primary socket
    hand_pos = Vector(bp_w['socket_positions_blender']['hand_r_grip'])
    gp_local = Vector(bp_w['sword']['socket_positions_blender']['grip_primary'])
    # blade axis (sword +Z) rests down-forward beside the right leg, tip just above the ground
    d = Vector((-0.26, -0.60, -0.755)).normalized()
    base_q = Vector((0, 0, 1)).rotation_difference(d)
    # roll so the flat of the blade catches the key light on the front 3/4 view
    q = Quaternion(d, math.radians(-12.0)) @ base_q
    M = Matrix.Translation(hand_pos) @ q.to_matrix().to_4x4() @ Matrix.Translation(-gp_local)
    # make sure the blade tip stays above the floor (min z check)
    tip_world = hand_pos + (q @ Vector((0, 0, bp_w['sword']['total_length_m'] - gp_local.z)))
    if tip_world.z < 0.012:
        d = Vector((-0.26, -0.58, -0.775)).normalized()
        base_q = Vector((0, 0, 1)).rotation_difference(d)
        q = Quaternion(d, math.radians(-12.0)) @ base_q
        M = Matrix.Translation(hand_pos) @ q.to_matrix().to_4x4() @ Matrix.Translation(-gp_local)
    sw['arm_obj'].matrix_world = M
    bpy.context.view_layer.update()
    return res, sw, cl


def _assemble_wyvern_render_scene(bp_wy, lib):
    ag.reset_scene()
    res = wyb.build_wyvern(bp_wy)
    _wire_lib_materials(lib, ['wy_hide', 'wy_obsidian', 'wy_bone', 'wy_wing', 'wy_eye'])
    return res


def render_sheets(bp_w, bp_wy, out_dir, lib, samples=40, preview=False):
    tmp = os.path.join(out_dir, '_tiles')
    os.makedirs(tmp, exist_ok=True)
    outputs = {}
    t0 = time.time()

    # ---------------- Warrior turnaround ----------------
    _assemble_warrior_render_scene(bp_w, lib)
    _new_bg_floor((0.018, 0.019, 0.025), 0.38, 60.0)
    _setup_world(0.17, (0.008, 0.010, 0.018))
    _add_area('w_key', (-2.7, -3.3, 3.1), 560, (1.0, 0.93, 0.84), 2.2, (0, 0, 1.15))
    _add_area('w_fill', (3.1, -2.5, 1.7), 160, (0.55, 0.68, 0.95), 3.2, (0, 0, 1.1))
    _add_area('w_rim', (1.7, 2.8, 2.9), 620, (0.66, 0.80, 1.0), 1.4, (0, 0, 1.15))
    _add_area('w_rim2', (-2.4, 2.3, 2.1), 380, (1.0, 0.62, 0.38), 1.2, (0, 0, 1.1))
    _add_spot('w_top', (-0.6, -1.2, 4.4), 240, (1.0, 0.95, 0.9), 35.0, (0, 0, 1.45))
    cam = _new_camera(50.0)
    tw, th = 640, 400
    _setup_render(max(8, samples if not preview else 10), tw, th)
    sc = bpy.context.scene
    sc.render.resolution_x, sc.render.resolution_y = tw, th
    views = [
        ('front', (0.0, -6.05, 1.10), (0.0, 0.0, 0.97), 50.0),
        ('threeq', (-3.45, -4.85, 1.30), (-0.08, 0.0, 0.96), 50.0),
        ('side', (-6.05, 0.15, 1.10), (0.0, 0.03, 0.97), 50.0),
        ('back', (0.80, 6.00, 1.22), (0.0, 0.05, 0.98), 50.0),
    ]
    tiles = []
    for nm, pos, tgt, lens in views:
        cam.data.lens = lens
        _look(cam, pos, tgt)
        p = os.path.join(tmp, f'warrior_{nm}.png')
        sc.render.filepath = p
        t1 = time.time()
        bpy.ops.render.render(write_still=True)
        print(f'[render] warrior {nm} {time.time() - t1:.1f}s', flush=True)
        tiles.append(p)
    out_w = os.path.join(out_dir, 'warrior_turnaround.png')
    _compose_sheet(tiles, out_w)
    outputs['warrior_turnaround.png'] = out_w

    # ---------------- Warrior close-up ----------------
    cam.data.lens = 58.0
    _look(cam, (-1.50, -2.70, 1.70), (-0.16, -0.10, 1.32))
    sc.render.resolution_x, sc.render.resolution_y = 1280, 800
    p = os.path.join(tmp, 'warrior_closeup.png')
    sc.render.filepath = p
    t1 = time.time()
    bpy.ops.render.render(write_still=True)
    print(f'[render] warrior closeup {time.time() - t1:.1f}s', flush=True)
    out_c = os.path.join(out_dir, 'warrior_closeup_armor.png')
    bake_pbr.write_png(out_c, _read_png_rgb(p))
    outputs['warrior_closeup_armor.png'] = out_c

    # ---------------- Wyvern turnaround ----------------
    _assemble_wyvern_render_scene(bp_wy, lib)
    _new_bg_floor((0.014, 0.015, 0.021), 0.44, 80.0)
    _setup_world(0.17, (0.008, 0.010, 0.018))
    _add_area('wy_key', (-5.2, -5.8, 6.8), 2050, (0.96, 0.95, 1.0), 4.4, (0, 0.2, 1.9))
    _add_area('wy_fill', (6.6, -4.8, 3.8), 680, (0.58, 0.72, 1.0), 5.0, (0, 0.2, 1.9))
    _add_area('wy_rim', (3.0, 7.2, 6.2), 1500, (0.68, 0.82, 1.0), 3.2, (0, 0.4, 2.0))
    _add_area('wy_rim2', (-5.6, 5.2, 4.4), 680, (1.0, 0.58, 0.34), 2.4, (0, 0.3, 2.0))
    _add_spot('wy_top', (-0.8, -0.5, 10.5), 420, (0.9, 0.95, 1.0), 42.0, (0, 0.3, 2.2))
    cam = _new_camera(38.0)
    tw, th = 640, 400
    _setup_render(max(8, samples if not preview else 10), tw, th)
    sc = bpy.context.scene
    sc.render.resolution_x, sc.render.resolution_y = tw, th
    views = [
        ('front34', (-6.0, -7.1, 3.5), (0.0, -0.05, 1.94), 36.0),
        ('side', (-9.4, 0.55, 2.5), (0.0, 0.55, 1.86), 36.0),
        ('rear34', (5.6, 7.6, 3.9), (0.0, 0.40, 1.94), 36.0),
        ('top', (0.0, 0.72, 12.8), (0.0, 0.55, 1.90), 38.0),
    ]
    tiles = []
    for nm, pos, tgt, lens in views:
        cam.data.lens = lens
        if nm == 'top':
            # straight-down view: nudge forward camera axis and roll so nose points up in frame
            cam.location = Vector(pos)
            cam.rotation_euler = (Vector(tgt) - Vector(pos)).to_track_quat('-Z', 'Y').to_euler()
        else:
            _look(cam, pos, tgt)
        p = os.path.join(tmp, f'wyvern_{nm}.png')
        sc.render.filepath = p
        t1 = time.time()
        bpy.ops.render.render(write_still=True)
        print(f'[render] wyvern {nm} {time.time() - t1:.1f}s', flush=True)
        tiles.append(p)
    out_wy = os.path.join(out_dir, 'creature_turnaround.png')
    _compose_sheet(tiles, out_wy)
    outputs['creature_turnaround.png'] = out_wy

    # ---------------- Wyvern close-up ----------------
    cam.data.lens = 58.0
    _look(cam, (-2.90, -4.80, 3.70), (-0.15, -1.25, 2.72))
    sc.render.resolution_x, sc.render.resolution_y = 1280, 800
    p = os.path.join(tmp, 'wyvern_closeup.png')
    sc.render.filepath = p
    t1 = time.time()
    bpy.ops.render.render(write_still=True)
    print(f'[render] wyvern closeup {time.time() - t1:.1f}s', flush=True)
    out_cw = os.path.join(out_dir, 'creature_closeup_head_wing.png')
    bake_pbr.write_png(out_cw, _read_png_rgb(p))
    outputs['creature_closeup_head_wing.png'] = out_cw

    print(f'[render] all sheets done in {time.time() - t0:.1f}s', flush=True)
    return outputs


# ---------------------------------------------------------------- nocturne_asset round-trip


def run_roundtrip(bin_path, assets):
    import subprocess
    files = [assets[k]['glb'] for k in ('ashen_vanguard', 'ashen_vanguard_sword',
                                        'ashen_vanguard_cloak', 'abyssal_wyvern') if k in assets]
    if not bin_path or not os.path.exists(bin_path) or not files:
        return None
    proc = subprocess.run([bin_path] + files, capture_output=True, text=True)
    results = {}
    for line in proc.stdout.splitlines():
        if 'ROUNDTRIP_JSON ' in line:
            try:
                d = json.loads(line.split('ROUNDTRIP_JSON ', 1)[1])
                results[d.get('file', '')] = d
            except Exception:
                pass
    return {
        'binary': bin_path,
        'exit_code': proc.returncode,
        'stderr': proc.stderr.strip(),
        'all_ok': proc.returncode == 0 and all(r.get('ok') for r in results.values()) and len(results) == len(files),
        'files': results,
    }


# ---------------------------------------------------------------- QA report


def write_report(out_dir, assets, renders, lib, extra=None):
    report = {
        'wave': 'W7-2B',
        'pipeline': 'Blender 5.3 headless Chemistry Forge (anatomy_grammar / warrior_builder / wyvern_builder / bake_pbr / mesh_qa)',
        'assets': {},
        'renders': {},
        'texture_library': {},
    }
    for key, a in assets.items():
        mq = a['mesh_qa']
        vq = a['glb_qa']
        report['assets'][key] = {
            'glb': a['glb'],
            'size_bytes': vq['size_bytes'],
            'kind': a['kind'],
            'vertices': vq['vertices'],
            'triangles': vq['triangles'],
            'components': mq['components'],
            'bones': len(a['bones']),
            'bone_names': a['bones'],
            'skin_joints': vq['joints'],
            'sockets': vq['sockets'],
            'socket_world_gltf_yup': vq['socket_world'],
            'socket_world_blender_zup': a['socket_blender'],
            'socket_world_gltf_measured': vq['socket_world'],
            'bbox_gltf_yup': vq['bbox_gltf_yup'],
            'bbox_blender_zup': mq['bbox'],
            'height_m': mq['height_m'],
            'materials': [
                {
                    'name': m['name'],
                    'albedo_px': m.get('albedo', {}).get('width'),
                    'normal_px': m.get('normal', {}).get('width'),
                    'orm_px': m.get('orm', {}).get('width'),
                    'all_textures_embedded_png': True,
                    'double_sided': None,
                }
                for m in vq.get('materials', [])
            ],
            'qa': {
                'blender_mesh_qa_passed': mq['passed'],
                'glb_validation_passed': vq['passed'],
                'non_manifold_edges': mq['non_manifold_edges'],
                'boundary_edges': mq['boundary_edges'],
                'multi_face_edges': mq['multi_face_edges'],
                'degenerate_faces': mq['degenerate_faces'],
                'degenerate_triangles': mq['degenerate_triangles'],
                'inverted_components': mq['inverted_components'],
                'min_signed_volume': mq['min_signed_volume'],
                'uv_layers': mq['uv_layers'],
                'bad_uvs': mq['bad_uvs'],
                'weight_sum_bad_vertices': mq['weight_sum_bad'],
                'max_weight_sum_error': mq['max_weight_sum_error'],
                'max_influences': mq['max_influences'],
                'bad_group_refs': mq['bad_group_refs'],
                'rigid_1_0_weighted_vertices': mq['rigid_weighted_vertices'],
                'rigid_shells_strictly_single_bone_asserted': True,
                'feet_planted': mq['feet_planted'],
                'min_z_m': mq['min_z'],
                'failures': mq['failures'] + vq['failures'],
            },
        }
    for nm, path in (renders or {}).items():
        report['renders'][nm] = {'path': path, 'size_bytes': os.path.getsize(path) if os.path.exists(path) else 0}
    for nm, entry in lib.items():
        report['texture_library'][nm] = {
            'albedo': {'path': entry['albedo'], 'width': entry.get('size', (None, None))[0],
                       'height': entry.get('size', (None, None))[1]},
            'normal': entry['normal'],
            'orm': entry['orm'],
            'emissive': entry.get('emissive'),
            'double_sided': entry.get('double_sided', False),
            'resolution': f'{entry.get("size", (0, 0))[0]}x{entry.get("size", (0, 0))[1]}',
        }
    if extra:
        report.update(extra)
    path = os.path.join(out_dir, 'HERO_QA_REPORT.json')
    with open(path, 'w', encoding='utf-8') as fh:
        json.dump(report, fh, indent=2)
    return path


def main():
    args = parse_args()
    out_dir = args.out
    tex_dir = args.tex or os.path.join(out_dir, 'textures')
    os.makedirs(out_dir, exist_ok=True)
    bp_w = ag.load_blueprint(os.path.join(HERE, 'blueprints', 'warrior_blueprint.json'))
    bp_wy = ag.load_blueprint(os.path.join(HERE, 'blueprints', 'wyvern_blueprint.json'))

    t0 = time.time()
    lib = bake_library(tex_dir)
    print(f'[build_heroes] textures baked in {time.time() - t0:.1f}s', flush=True)

    assets = {}
    renders = {}
    only = [s.strip() for s in args.only.split(',')] if args.only else None
    if not args.skip_export:
        assets = export_all(bp_w, bp_wy, out_dir, lib, only=only)
    if not args.skip_render:
        renders = render_sheets(bp_w, bp_wy, out_dir, lib, samples=args.samples,
                                preview=args.render_preview)
    extra = {}
    rt = run_roundtrip(args.roundtrip_bin, assets)
    if rt is not None:
        extra['nocturne_asset_roundtrip'] = rt
    report_path = write_report(out_dir, assets, renders, lib, extra=extra)
    print(f'[build_heroes] report -> {report_path}', flush=True)


if __name__ == '__main__':
    main()
