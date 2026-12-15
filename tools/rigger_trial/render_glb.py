"""Imports one rigged GLB into Blender and renders six 1200x1200 Cycles CPU (3 threads, 24 samples)
pictures into the output directory: rest_front, rest_side (bones overlaid in front), weights
(strongest joint vertex colour, 22 colours), walk, jump, attack.

Run: nice -n 10 blender -b --python tools/rigger_trial/render_glb.py -- <rigged.glb> <out_dir> <mesh_name>
"""
import bpy, sys, os, math, colorsys, json
import numpy as np
from mathutils import Vector

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__))))
import measure

argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
glb_path, out_dir, mesh_name = argv[0], argv[1], argv[2]
ONLY = argv[3] if len(argv) > 3 else None
os.makedirs(out_dir, exist_ok=True)

POSE_TIMES = {"walk": 0.5, "jump": 0.4, "heavy_attack": 0.2}
FPS = 24

doc_data, binary = measure.read_glb(glb_path)
P = None
JO = None
WE = None
T = None
mesh_pos = []
mesh_idx = []
voff = 0
for mesh in doc_data["meshes"]:
    for prim in mesh["primitives"]:
        pos = measure.accessor(doc_data, binary, prim["attributes"]["POSITION"])
        if "JOINTS_0" in prim["attributes"]:
            jo = measure.accessor(doc_data, binary, prim["attributes"]["JOINTS_0"]).astype(int)
            we = measure.accessor(doc_data, binary, prim["attributes"]["WEIGHTS_0"])
            mesh_pos.append(pos); JO = jo if JO is None else np.vstack([JO, jo]); WE = we if WE is None else np.vstack([WE, we])
        idx = measure.accessor(doc_data, binary, prim["indices"]).astype(int).reshape(-1, 3) + voff
        mesh_idx.append(idx); voff += len(pos)
P_gltf = np.vstack(mesh_pos)
T = np.vstack(mesh_idx)
if JO is None:
    raise RuntimeError("no skinning attributes")
strongest_joint = JO[np.arange(len(P_gltf)), np.argmax(WE, axis=1)]

def gltf_to_blender(a):
    # Blender glTF importer maps glTF (x, y, z) [+Y up, +Z front] to Blender (x, -z, y) [+Z up, -Y front].
    out = np.empty_like(a)
    out[:, 0] = a[:, 0]; out[:, 1] = -a[:, 2]; out[:, 2] = a[:, 1]
    return out

P = gltf_to_blender(P_gltf)

# ---------- Blender scene ----------
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.engine = 'CYCLES'
scene.cycles.device = 'CPU'
scene.cycles.samples = 24
scene.cycles.use_denoising = True
scene.render.threads_mode = 'FIXED'
scene.render.threads = 3
scene.render.resolution_x = 1200
scene.render.resolution_y = 1200
scene.render.resolution_percentage = 100
scene.render.image_settings.file_format = 'PNG'
scene.render.image_settings.color_mode = 'RGB'
scene.render.film_transparent = False
scene.render.fps = FPS

# Import the rigged GLB (this is also the standard-tool acceptance check).
res = bpy.ops.import_scene.gltf(filepath=glb_path)
print("GLTF_IMPORT_RESULT", res)
armature = None
body = None
for o in bpy.context.scene.objects:
    if o.type == 'ARMATURE':
        armature = o
    elif o.type == 'MESH' and o.name.startswith("HumanoidActorMesh"):
        body = o
    elif o.type == 'MESH':
        # importer helper object (e.g. Icosphere bone shape); never rendered
        o.hide_render = True
print("IMPORTED", json.dumps({
    "armature": armature.name if armature else None,
    "bones": len(armature.data.bones) if armature else 0,
    "actions": sorted(a.name for a in bpy.data.actions),
    "body_verts": len(body.data.vertices) if body else None,
    "body_vgroups": len(body.vertex_groups) if body else None,
}))

# World grey
world = bpy.data.worlds.new("W9World")
world.use_nodes = True
bg = world.node_tree.nodes["Background"]
bg.inputs[0].default_value = (0.20, 0.20, 0.20, 1.0)
bg.inputs[1].default_value = 0.8
scene.world = world

# Neutral grey material (roughness 0.8, base 0.5)
def make_grey(name="W9Grey"):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes.get("Principled BSDF")
    bsdf.inputs["Base Color"].default_value = (0.5, 0.5, 0.5, 1.0)
    bsdf.inputs["Roughness"].default_value = 0.8
    if "Specular IOR Level" in bsdf.inputs:
        bsdf.inputs["Specular IOR Level"].default_value = 0.25
    return mat

grey = make_grey()
if body:
    body.data.materials.clear()
    body.data.materials.append(grey)

# Lights
def add_area(name, loc, target, energy, size):
    bpy.ops.object.light_add(type='AREA', location=loc)
    lt = bpy.context.active_object
    lt.name = name
    lt.data.energy = energy
    lt.data.size = size
    d = Vector(target) - Vector(loc)
    lt.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
    return lt

add_area("Key", (-2.4, -3.0, 3.2), (0, 0, 1.0), 420, 2.6)
add_area("Fill", (3.0, -2.2, 1.7), (0, 0, 0.95), 170, 2.6)
add_area("Rim", (0.6, 3.0, 2.7), (0, 0, 1.05), 320, 2.2)

# Camera
bpy.ops.object.camera_add(location=(0, -5, 0.875))
cam = bpy.context.active_object
cam.name = "W9Cam"
scene.camera = cam

def aim_camera(loc, target, ortho=True, ortho_scale=2.15, lens=45):
    cam.location = loc
    d = Vector(target) - Vector(loc)
    cam.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
    if ortho:
        cam.data.type = 'ORTHO'
        cam.data.ortho_scale = ortho_scale
    else:
        cam.data.type = 'PERSP'
        cam.data.lens = lens

# ---------- weights mesh (vertex colours by strongest joint, 22 distinct colours) ----------
palette = []
for i in range(22):
    r, g, b = colorsys.hsv_to_rgb((i * 0.61803398875) % 1.0, 0.82, 0.95)
    palette.append((r, g, b, 1.0))
wmesh = bpy.data.meshes.new("WeightsMesh")
wmesh.from_pydata(P.tolist(), [], T.tolist())
wmesh.update()
wobj = bpy.data.objects.new("WeightsMesh", wmesh)
scene.collection.objects.link(wobj)
col_attr = wmesh.color_attributes.new(name="Col", type='FLOAT_COLOR', domain='POINT')
for i, j in enumerate(strongest_joint):
    col_attr.data[i].color = palette[int(j) % 22]
wmat = bpy.data.materials.new("W9Weights")
wmat.use_nodes = True
nt = wmat.node_tree
for node in list(nt.nodes):
    nt.nodes.remove(node)
out_node = nt.nodes.new("ShaderNodeOutputMaterial")
emit = nt.nodes.new("ShaderNodeEmission")
vcol = nt.nodes.new("ShaderNodeVertexColor")
vcol.layer_name = "Col"
emit.inputs["Strength"].default_value = 1.0
nt.links.new(vcol.outputs["Color"], emit.inputs["Color"])
nt.links.new(emit.outputs["Emission"], out_node.inputs["Surface"])
wmesh.materials.append(wmat)
wobj.hide_render = True

# ---------- skeleton bones (emissive cylinders + joint spheres) for rest_side ----------
bone_mat = bpy.data.materials.new("W9Bones")
bone_mat.use_nodes = True
bs = bone_mat.node_tree.nodes.get("Principled BSDF")
bs.inputs["Base Color"].default_value = (1.0, 0.38, 0.03, 1.0)
bs.inputs["Emission Color"].default_value = (1.0, 0.35, 0.02, 1.0)
bs.inputs["Emission Strength"].default_value = 4.0

world_mats, _ = measure.world_matrices(doc_data)
joint_pos_gltf = np.array([world_mats[n][:3, 3] for n in doc_data["skins"][0]["joints"]], dtype=float)
joint_pos = gltf_to_blender(joint_pos_gltf)
# glTF +Y up -> Blender Z up, glTF Z front -> Blender -Y. Exported-from-Blender orientation is preserved;
# verify against imported body bbox (Blender Z is height).
children = {i: [] for i in range(22)}
for i, p in enumerate(measure.PARENTS):
    if p >= 0:
        children[p].append(i)
bone_objs = []
OFFSET = Vector((1.5, 0, 0))  # toward the +X side camera; invisible under orthographic projection
for i in range(22):
    a = Vector(joint_pos[i])
    if children[i]:
        b = Vector(joint_pos[children[i]].mean(axis=0))
    elif measure.PARENTS[i] >= 0:
        b = a + 0.45 * (a - Vector(joint_pos[measure.PARENTS[i]]))
    else:
        b = a + Vector((0, 0, 0.1))
    length = (b - a).length
    if length < 1e-4:
        continue
    mid = (a + b) * 0.5 + OFFSET
    bpy.ops.mesh.primitive_cylinder_add(vertices=12, radius=0.018, depth=length, location=mid)
    cyl = bpy.context.active_object
    cyl.rotation_euler = (b - a).to_track_quat('Z', 'Y').to_euler()
    cyl.data.materials.append(bone_mat)
    cyl.hide_render = True
    bone_objs.append(cyl)
    bpy.ops.mesh.primitive_uv_sphere_add(segments=12, ring_count=8, radius=0.032, location=a + OFFSET)
    sph = bpy.context.active_object
    sph.data.materials.append(bone_mat)
    sph.hide_render = True
    bone_objs.append(sph)

def set_bone_visibility(v):
    for o in bone_objs:
        o.hide_render = not v

def set_weights_visibility(v, body_v):
    wobj.hide_render = not v
    if body:
        body.hide_render = not body_v

def render_to(name):
    scene.render.filepath = os.path.join(out_dir, name + ".png")
    bpy.ops.render.render(write_still=True)
    print("RENDERED", name, scene.render.filepath)

def set_clip(name, t):
    if not armature or not armature.animation_data:
        raise RuntimeError("no armature animation")
    ad = armature.animation_data
    ad.use_nla = False
    act = bpy.data.actions.get(name)
    if act is None:
        raise RuntimeError(f"action {name} missing")
    ad.action = act
    try:
        if hasattr(ad, "action_slot") and len(act.slots) > 0:
            ad.action_slot = act.slots[0]
    except Exception as exc:
        print("SLOT_SET_NOTE", exc)
    frame = t * FPS
    whole = int(math.floor(frame))
    scene.frame_set(whole, subframe=frame - whole)
    bpy.context.view_layer.update()

# Rest pose: disable animation and set pose bones to rest
if armature:
    if armature.animation_data:
        armature.animation_data.action = None
        armature.animation_data.use_nla = False
        for tr in armature.animation_data.nla_tracks:
            tr.mute = True
    armature.data.pose_position = 'REST'
scene.frame_set(0)
bpy.context.view_layer.update()

if ONLY == "weights":
    set_bone_visibility(False)
    set_weights_visibility(True, False)
    scene.view_settings.view_transform = 'Standard'
    aim_camera((0, -5, 0.875), (0, 0, 0.875), ortho=True, ortho_scale=2.15)
    render_to("weights")
    print("RENDER_DONE", mesh_name)
    sys.exit(0)

# 1. rest_front.png (grey body, orthographic front)
set_weights_visibility(False, True)
set_bone_visibility(False)
aim_camera((0, -5, 0.875), (0, 0, 0.875), ortho=True, ortho_scale=2.15)
render_to("rest_front")

# 2. rest_side.png (bones drawn in front via orthographic view-axis offset)
set_bone_visibility(True)
aim_camera((5, 0, 0.875), (0, 0, 0.875), ortho=True, ortho_scale=2.15)
render_to("rest_side")

# 3. weights.png (22-colour strongest joint vertices, front orthographic)
set_bone_visibility(False)
set_weights_visibility(True, False)
scene.view_settings.view_transform = 'Standard'
aim_camera((0, -5, 0.875), (0, 0, 0.875), ortho=True, ortho_scale=2.15)
render_to("weights")
scene.view_settings.view_transform = 'AgX'
set_weights_visibility(False, True)

# 4-6. Posed pictures, front three-quarter perspective
if armature:
    armature.data.pose_position = 'POSE'
az = math.radians(30.0)
target = (0.0, 0.0, 1.0)
dist = 3.15
cam_loc = (dist * math.sin(az), -dist * math.cos(az), 1.25)
aim_camera(cam_loc, target, ortho=False, lens=45)
for clip, shot in (("walk", "walk"), ("jump", "jump"), ("heavy_attack", "attack")):
    set_clip(clip, POSE_TIMES[clip])
    # print evaluated mesh bbox to confirm the pose deformed the mesh
    deps = bpy.context.evaluated_depsgraph_get()
    if body:
        ev = body.evaluated_get(deps)
        bb = [ev.matrix_world @ Vector(c) for c in ev.bound_box]
        zs = [v.z for v in bb]
        print("POSE_BBOX", clip, POSE_TIMES[clip], "z", round(min(zs), 3), round(max(zs), 3))
    render_to(shot)

print("RENDER_DONE", mesh_name)
