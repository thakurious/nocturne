"""
Tier-1 item 3: fixed-lighting turntable renders of (a) the baked CAD low-poly
and (b) the "current style" boxes part, as clay + shaded, composited side by
side, 4 views. CPU Cycles by default; pass "EEVEE" or "CYCLES_GPU" as the
second CLI arg to test the alternative engine/device (GPU runs must be
wrapped in `flock` by the caller, not by this script).

Run with:
  flock out/gpu.lock nice -n 10 blender -b --python scripts/blender_turntable.py -- <workdir> CYCLES_CPU
  flock out/gpu.lock nice -n 10 blender -b --python scripts/blender_turntable.py -- <workdir> EEVEE
"""
import bpy
import sys
import time
import json
import math
from pathlib import Path
from mathutils import Vector

argv = sys.argv
argv = argv[argv.index("--") + 1:] if "--" in argv else []
WORK = Path(argv[0])
ENGINE = argv[1] if len(argv) > 1 else "CYCLES_CPU"
OUT = WORK / "out" / "blender"
BLEND = OUT / "scene.blend"

timings = {"engine_requested": ENGINE}


def tic():
    return time.perf_counter()


def tock(t0):
    return time.perf_counter() - t0


bpy.ops.wm.open_mainfile(filepath=str(BLEND))
scene = bpy.context.scene

lod1 = bpy.data.objects["LOD1_30pct"]
current_style = bpy.data.objects["CurrentStyle"]
for ob in bpy.data.objects:
    ob.hide_render = ob.name not in ("LOD1_30pct", "CurrentStyle")

# ---------------------------------------------------------------------------
# PBR material for LOD1 driven by the bake textures (A5's "texture from bakes")
# ---------------------------------------------------------------------------
pbr = bpy.data.materials.new("PBR_from_bakes")
pbr.use_nodes = True
nt = pbr.node_tree
for n in list(nt.nodes):
    nt.nodes.remove(n)
bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
outp = nt.nodes.new("ShaderNodeOutputMaterial")
nt.links.new(bsdf.outputs["BSDF"], outp.inputs["Surface"])


def load_img_node(path, non_color=True):
    img = bpy.data.images.load(str(path))
    if non_color:
        img.colorspace_settings.name = 'Non-Color'
    node = nt.nodes.new("ShaderNodeTexImage")
    node.image = img
    return node


normal_tex = load_img_node(OUT / "bake_normal.png")
ao_tex = load_img_node(OUT / "bake_ao.png")
curv_tex = load_img_node(OUT / "bake_curvature.png")

normal_map = nt.nodes.new("ShaderNodeNormalMap")
nt.links.new(normal_tex.outputs["Color"], normal_map.inputs["Color"])
nt.links.new(normal_map.outputs["Normal"], bsdf.inputs["Normal"])

# base colour: steel grey modulated by AO (multiply) and edge wear from
# curvature (brighten convex edges slightly) -- a minimal A5-style recipe
mix_ao = nt.nodes.new("ShaderNodeMixRGB")
mix_ao.blend_type = 'MULTIPLY'
mix_ao.inputs["Fac"].default_value = 0.6
mix_ao.inputs["Color1"].default_value = (0.55, 0.56, 0.58, 1.0)
nt.links.new(ao_tex.outputs["Color"], mix_ao.inputs["Color2"])

edge_wear = nt.nodes.new("ShaderNodeMixRGB")
edge_wear.blend_type = 'ADD'
edge_wear.inputs["Fac"].default_value = 0.25
nt.links.new(mix_ao.outputs["Color"], edge_wear.inputs["Color1"])
nt.links.new(curv_tex.outputs["Color"], edge_wear.inputs["Color2"])
nt.links.new(edge_wear.outputs["Color"], bsdf.inputs["Base Color"])

rough_mix = nt.nodes.new("ShaderNodeMixRGB")
rough_mix.blend_type = 'SUBTRACT'
rough_mix.inputs["Fac"].default_value = 0.3
rough_mix.inputs["Color1"].default_value = (0.5, 0.5, 0.5, 1.0)
nt.links.new(curv_tex.outputs["Color"], rough_mix.inputs["Color2"])
nt.links.new(rough_mix.outputs["Color"], bsdf.inputs["Roughness"])

lod1.data.materials.clear()
lod1.data.materials.append(pbr)

clay_mat = bpy.data.materials.new("Clay")
clay_mat.use_nodes = True
cb = clay_mat.node_tree.nodes.get("Principled BSDF")
cb.inputs["Base Color"].default_value = (0.75, 0.75, 0.75, 1.0)
cb.inputs["Roughness"].default_value = 0.9

# ---------------------------------------------------------------------------
# Camera + fixed lighting, shared by both objects and all views
# ---------------------------------------------------------------------------
cam_data = bpy.data.cameras.new("cam")
cam_data.lens = 50
cam = bpy.data.objects.new("cam", cam_data)
scene.collection.objects.link(cam)
scene.camera = cam

sun = bpy.data.lights.new("key", type='SUN')
sun.energy = 3.0
sun_obj = bpy.data.objects.new("key", sun)
scene.collection.objects.link(sun_obj)
sun_obj.rotation_euler = (math.radians(55), 0, math.radians(35))

fill = bpy.data.lights.new("fill", type='SUN')
fill.energy = 0.8
fill_obj = bpy.data.objects.new("fill", fill)
scene.collection.objects.link(fill_obj)
fill_obj.rotation_euler = (math.radians(70), 0, math.radians(-120))

scene.render.resolution_x = 512
scene.render.resolution_y = 512
scene.render.film_transparent = False
world = bpy.data.worlds.new("W")
world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.82, 0.84, 0.88, 1.0)
scene.world = world

scene.render.threads_mode = 'FIXED'
scene.render.threads = 4

if ENGINE == "EEVEE":
    # Blender 5.3's enum is just 'BLENDER_EEVEE' (not '..._NEXT' as in some
    # 4.x docs); the first attempt used the wrong string and raised
    # TypeError before any render happened.
    scene.render.engine = 'BLENDER_EEVEE'
elif ENGINE == "CYCLES_GPU":
    scene.render.engine = 'CYCLES'
    scene.cycles.device = 'GPU'
    scene.cycles.samples = 32
    prefs = bpy.context.preferences.addons['cycles'].preferences
    prefs.compute_device_type = 'ONEAPI'
    prefs.get_devices()
    for d in prefs.devices:
        d.use = (d.type == 'ONEAPI')
    print("Cycles devices:", [(d.name, d.type, d.use) for d in prefs.devices])
else:
    scene.render.engine = 'CYCLES'
    scene.cycles.device = 'CPU'
    scene.cycles.samples = 32

VIEWS = [("front", 0), ("3q", 45), ("side", 90), ("back", 180)]


def frame_object(obj, azimuth_deg):
    bb_corners = [obj.matrix_world @ Vector(c) for c in obj.bound_box]
    center = sum(bb_corners, Vector()) / 8
    size = max((c - center).length for c in bb_corners) * 2
    az = math.radians(azimuth_deg)
    cam.location = center + Vector((math.sin(az), -math.cos(az), 0.35)) * size * 1.4
    direction = center - cam.location
    cam.rotation_euler = direction.to_track_quat('-Z', 'Y').to_euler()


render_times = {}
for obj, tag in [(lod1, "cad_bake"), (current_style, "current_style")]:
    # Only the object being rendered this pass may be visible. First attempt
    # left BOTH LOD1 and CurrentStyle permanently un-hidden (set once before
    # the loop instead of per-iteration) so every "current_style" render
    # frame actually contained both objects, with the other one dominating
    # the frame -- the two turntables looked identical until this was fixed.
    lod1.hide_render = (obj is not lod1)
    current_style.hide_render = (obj is not current_style)
    for view_name, az in VIEWS:
        for shading, mat in [("shaded", None), ("clay", clay_mat)]:
            # swap material for clay pass
            orig_mats = list(obj.data.materials)
            if shading == "clay":
                obj.data.materials.clear()
                obj.data.materials.append(clay_mat)
            frame_object(obj, az)
            out_path = OUT / f"turntable_{tag}_{view_name}_{shading}.png"
            scene.render.filepath = str(out_path)
            t0 = tic()
            bpy.ops.render.render(write_still=True)
            dt = tock(t0)
            render_times[f"{tag}_{view_name}_{shading}"] = dt
            print(f"rendered {tag} {view_name} {shading} in {dt:.2f}s -> {out_path.name}")
            if shading == "clay":
                obj.data.materials.clear()
                for m in orig_mats:
                    obj.data.materials.append(m)

timings["render_times_s"] = render_times
timings["engine_used"] = scene.render.engine
timings["device_used"] = getattr(scene.cycles, "device", "N/A") if scene.render.engine == 'CYCLES' else "N/A"
timings["samples"] = getattr(scene.cycles, "samples", None) if scene.render.engine == 'CYCLES' else None

with open(OUT / f"turntable_timings_{ENGINE}.json", "w") as f:
    json.dump(timings, f, indent=2)
print(json.dumps(timings, indent=2))
print("DONE turntable", ENGINE)
