"""
Tier-1 item 5: import the Poly Haven CC0 scan and render it in the same
turntable setup (fixed lighting/camera pattern) as the other two parts, for
a 3-way comparison. CPU Cycles, 512x512, 32 samples.

Run with: nice -n 10 blender -b --python scripts/blender_render_scan.py -- <workdir>
"""
import bpy
import sys
import math
import json
import time
from pathlib import Path
from mathutils import Vector

argv = sys.argv
argv = argv[argv.index("--") + 1:] if "--" in argv else []
WORK = Path(argv[0])
OUT = WORK / "out" / "blender"
GLTF = WORK / "downloads" / "polyhaven_wooden_crate_01" / "wooden_crate_01_1k.gltf"

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.threads_mode = 'FIXED'
scene.render.threads = 4

t0 = time.perf_counter()
bpy.ops.import_scene.gltf(filepath=str(GLTF))
import_s = time.perf_counter() - t0
# The crate glTF has THREE separate mesh objects (body, lid/band, nails --
# confirmed independently with trimesh: Cube.005=692, Cube.020=5508,
# Cube.001=376 faces). The first version of this script took only
# `selected_objects[0]`, rendering and counting just one part (692 "tris")
# -- looked plausible (a real polygon count) but was almost 10x too low and
# silently dropped 2 of the 3 parts from every render.
scan_parts = [o for o in bpy.context.selected_objects if o.type == 'MESH']
tri_count = sum(len(p.data.polygons) for p in scan_parts)
print(f"Scan imported: {len(scan_parts)} mesh objects, {tri_count} polygons total, in {import_s:.3f}s")
for p in scan_parts:
    print(f"  part {p.name}: {len(p.data.polygons)} polys")

# join all parts into one object for framing/rendering purposes only
bpy.ops.object.select_all(action='DESELECT')
for p in scan_parts:
    p.select_set(True)
bpy.context.view_layer.objects.active = scan_parts[0]
scan = scan_parts[0]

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

world = bpy.data.worlds.new("W")
world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.82, 0.84, 0.88, 1.0)
scene.world = world

scene.render.resolution_x = 512
scene.render.resolution_y = 512
scene.render.engine = 'CYCLES'
scene.cycles.device = 'CPU'
scene.cycles.samples = 32

VIEWS = [("front", 0), ("3q", 45), ("side", 90), ("back", 180)]


def frame_objects(objs, azimuth_deg):
    bb_corners = []
    for obj in objs:
        bb_corners.extend(obj.matrix_world @ Vector(c) for c in obj.bound_box)
    center = sum(bb_corners, Vector()) / len(bb_corners)
    size = max((c - center).length for c in bb_corners) * 2
    az = math.radians(azimuth_deg)
    cam.location = center + Vector((math.sin(az), -math.cos(az), 0.35)) * size * 1.4
    direction = center - cam.location
    cam.rotation_euler = direction.to_track_quat('-Z', 'Y').to_euler()


render_times = {}
for view_name, az in VIEWS:
    frame_objects(scan_parts, az)
    out_path = OUT / f"turntable_scan_{view_name}_shaded.png"
    scene.render.filepath = str(out_path)
    t0 = time.perf_counter()
    bpy.ops.render.render(write_still=True)
    dt = time.perf_counter() - t0
    render_times[view_name] = dt
    print(f"rendered scan {view_name} in {dt:.2f}s")

with open(OUT / "scan_render_timings.json", "w") as f:
    json.dump({"import_s": import_s, "tri_count": tri_count, "render_times_s": render_times}, f, indent=2)
print("DONE scan render")
