"""Exports the W9 test-set GLBs from Blender's Human Base Meshes bundle and the Poly Haven statue.

Run headless:  nice -n 10 blender -b --python tools/rigger_trial/export_meshes.py
Outputs to /data/kestrel-scratch/w4-W9/set/*.glb and prints one JSON line per mesh.
"""
import bpy, bmesh, json, os, math
from mathutils import Vector

BUNDLE = "/data/kestrel-scratch/w4-W9/human-base-meshes/human-base-meshes-bundle-v1.4.1/human_base_meshes_bundle.blend"
STATUE = "/data/kestrel-scratch/w4-W6/raw/gothic_statue/gothic_statue_1k.gltf"
OUT = "/data/kestrel-scratch/w4-W9/set"
os.makedirs(OUT, exist_ok=True)


def reset():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def open_bundle():
    bpy.ops.wm.open_mainfile(filepath=BUNDLE)


def export_objects(objs, path):
    bpy.ops.object.select_all(action='DESELECT')
    for o in objs:
        o.select_set(True)
    bpy.context.view_layer.objects.active = objs[0]
    bpy.ops.export_scene.gltf(filepath=path, export_format='GLB', use_selection=True, export_apply=False)


def tri_count(ob):
    me = ob.data
    me.calc_loop_triangles()
    return len(me.loop_triangles), len(me.vertices)


def apply_mod(ob, mod):
    bpy.ops.object.select_all(action='DESELECT')
    ob.select_set(True)
    bpy.context.view_layer.objects.active = ob
    bpy.ops.object.modifier_apply(modifier=mod.name)


def duplicate(ob, name):
    bpy.ops.object.select_all(action='DESELECT')
    ob.select_set(True)
    bpy.context.view_layer.objects.active = ob
    bpy.ops.object.duplicate()
    dup = bpy.context.view_layer.objects.active
    dup.name = name
    return dup


def strip_modifiers(ob):
    for m in list(ob.modifiers):
        ob.modifiers.remove(m)


def make_exportable(src_name, out_name, apply_transforms=True):
    """Copy a collection object out of the open bundle and clear any multires/subdiv."""
    src = bpy.data.objects[src_name]
    ob = bpy.data.objects.new(out_name, src.data.copy())
    bpy.context.scene.collection.objects.link(ob)
    strip_modifiers(ob)
    ob.matrix_world = src.matrix_world.copy()
    bpy.context.view_layer.objects.active = ob
    ob.select_set(True)
    if apply_transforms:
        bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    return ob


def bounds(ob):
    vs = [ob.matrix_world @ v.co for v in ob.data.vertices]
    bmin = [min(v[i] for v in vs) for i in range(3)]
    bmax = [max(v[i] for v in vs) for i in range(3)]
    return bmin, bmax


results = []


def record(name, path, objs, note=""):
    tris = 0
    verts = 0
    for o in objs:
        t, v = tri_count(o)
        tris += t
        verts += v
    bmin, bmax = bounds(objs[0])
    results.append({
        "mesh": name, "path": path, "triangles": tris, "vertices": verts,
        "objects": [o.name for o in objs],
        "boundsMin": [round(x, 4) for x in bmin], "boundsMax": [round(x, 4) for x in bmax],
        "bytes": os.path.getsize(path), "note": note,
    })
    print("EXPORTED", json.dumps(results[-1]))


# --- base meshes from the bundle (base topology, multires not applied) ---------------------------------
open_bundle()
for src_name, out_name in [
    ("GEO-body_male_realistic", "realistic_male"),
    ("GEO-body_female_realistic", "realistic_female"),
    ("GEO-body_male_stylized", "stylized_male"),
    ("GEO-body_female_stylized", "stylized_female"),
]:
    ob = make_exportable(src_name, out_name)
    p = os.path.join(OUT, out_name + ".glb")
    export_objects([ob], p)
    record(out_name, p, [ob], "base mesh, modifiers removed; Blender -Y front -> glTF +Z")

# --- clothing: shirt (torso + upper arms duplicated, inflated 1.5 cm) + backpack box ---------------------
ob = make_exportable("GEO-body_male_realistic", "clothing_body")
me = ob.data
bmin, bmax = bounds(ob)
cx = 0.5 * (bmin[0] + bmax[0])
H = bmax[2] - bmin[2]
zmin = bmin[2]
# Select torso + upper-arm vertices: torso slab and the two upper-arm regions.
sel = []
for v in me.vertices:
    x = v.co.x - cx
    y = v.co.y
    z = v.co.z - zmin
    torso = (0.42 * H <= z <= 0.86 * H) and abs(x) <= 0.112 * H and abs(y) <= 0.13 * H
    upper_arm = (0.63 * H <= z <= 0.86 * H) and (0.095 * H <= abs(x) <= 0.27 * H) and abs(y) <= 0.13 * H
    if torso or upper_arm:
        sel.append(v.index)
sel_set = set(sel)
# Moderately close selection: keep faces whose vertices are all selected.
shirt_polys = [list(p.vertices) for p in me.polygons if all(i in sel_set for i in p.vertices)]
used = sorted({i for poly in shirt_polys for i in poly})
remap = {old: new for new, old in enumerate(used)}
sme = bpy.data.meshes.new("Shirt")
scoords = []
normals = {}
for i in used:
    v = me.vertices[i]
    scoords.append(v.co.copy())
    normals[i] = v.normal.copy()
sme.from_pydata([tuple(c + normals[i] * 0.015) for c, i in zip(scoords, used)], [], [[remap[i] for i in poly] for poly in shirt_polys])
sme.update()
shirt = bpy.data.objects.new("Shirt", sme)
shirt.location = ob.location
bpy.context.scene.collection.objects.link(shirt)
shirt.matrix_world = ob.matrix_world.copy()

# Backpack box touching the back (+Y is the back because toes point to -Y).
back_y = max(v.co.y for v in me.vertices if abs(v.co.x - cx) <= 0.09 * H and 0.56 * H <= (v.co.z - zmin) <= 0.80 * H)
bx0, bx1 = cx - 0.14 * H, cx + 0.14 * H
bz0, bz1 = zmin + 0.56 * H, zmin + 0.80 * H
by0, by1 = back_y - 0.005, back_y + 0.13 * H
bpy.ops.mesh.primitive_cube_add(size=1.0, location=(0.5 * (bx0 + bx1), 0.5 * (by0 + by1), 0.5 * (bz0 + bz1)))
pack = bpy.context.active_object
pack.name = "Backpack"
pack.scale = (bx1 - bx0, by1 - by0, bz1 - bz0)
bpy.context.view_layer.objects.active = pack
bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
# Match body object's world offset if the applied transform moved the body.
body_world = ob.matrix_world.copy()
print("CLOTHING", json.dumps({"shirt_verts": len(used), "shirt_polys": len(shirt_polys), "back_y": round(back_y, 4), "H": round(H, 4), "pack": [round(bx0, 3), round(bx1, 3), round(by0, 3), round(by1, 3), round(bz0, 3), round(bz1, 3)]}))
p = os.path.join(OUT, "male_clothing.glb")
export_objects([ob, shirt, pack], p)
record("male_clothing", p, [ob, shirt, pack], "body + separate inflated shirt shell + rigid backpack box touching back")

# --- decimated realistic male ~5,000 triangles -----------------------------------------------------------
ob = make_exportable("GEO-body_male_realistic", "male_5k")
t, v = tri_count(ob)
tri_mod = ob.modifiers.new("Tri", "TRIANGULATE")
apply_mod(ob, tri_mod)
dec = ob.modifiers.new("Dec", "DECIMATE")
dec.decimate_type = 'COLLAPSE'
dec.ratio = 5000.0 / tri_count(ob)[0]
apply_mod(ob, dec)
p = os.path.join(OUT, "male_5k.glb")
export_objects([ob], p)
record("male_5k", p, [ob], "base realistic male decimated with Collapse")

# --- subdivided realistic male ~250,000 triangles --------------------------------------------------------
ob = make_exportable("GEO-body_male_realistic", "male_250k")
sub = ob.modifiers.new("Sub", "SUBSURF")
sub.levels = 2
sub.render_levels = 2
apply_mod(ob, sub)
t, v = tri_count(ob)
print("AFTER_SUBSURF", t, v)
if t > 250000:
    tri_mod = ob.modifiers.new("Tri", "TRIANGULATE")
    apply_mod(ob, tri_mod)
    t2 = tri_count(ob)[0]
    dec = ob.modifiers.new("Dec", "DECIMATE")
    dec.decimate_type = 'COLLAPSE'
    dec.ratio = 250000.0 / t2
    apply_mod(ob, dec)
p = os.path.join(OUT, "male_250k.glb")
export_objects([ob], p)
record("male_250k", p, [ob], "base realistic male subdivided (Subsurf 2) then decimated to ~250k tris to stay under the 300k rigger budget")

# --- Poly Haven Gothic Statue (CC0) ----------------------------------------------------------------------
reset()
bpy.ops.import_scene.gltf(filepath=STATUE)
statue_objs = [o for o in bpy.context.scene.objects if o.type == 'MESH']
bpy.ops.object.select_all(action='DESELECT')
for o in statue_objs:
    o.select_set(True)
bpy.context.view_layer.objects.active = statue_objs[0]
bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
if len(statue_objs) > 1:
    bpy.ops.object.join()
statue = bpy.context.view_layer.objects.active
p = os.path.join(OUT, "gothic_statue.glb")
export_objects([statue], p)
record("gothic_statue", p, [statue], "Poly Haven gothic_statue 1k (27,739 tris source)")

with open("/data/kestrel-scratch/w4-W9/set/manifest.json", "w") as f:
    json.dump(results, f, indent=1)
print("ALL_DONE")
