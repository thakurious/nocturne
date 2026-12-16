"""Headless Blender 5.3 inspection & 4-view turnaround renderer for Colab-generated hero GLBs.

Usage:
    nice -n 10 blender --background --factory-startup --python tools/character_forge/inspect_colab_heroes.py -- \
        /data/nocturne-scratch/w7-models/raw /data/nocturne-scratch/w7-models/turnarounds
"""
import json
import math
import os
import sys
from pathlib import Path

import bpy
import mathutils


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def setup_render(width=640, height=400, samples=28):
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = samples
    scene.cycles.use_denoising = True
    scene.cycles.max_bounces = 4
    scene.cycles.diffuse_bounces = 2
    scene.cycles.glossy_bounces = 2
    scene.render.resolution_x = width
    scene.render.resolution_y = height
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.view_settings.view_transform = "AgX"

    world = bpy.data.worlds.new("StudioWorld")
    scene.world = world
    world.use_nodes = True
    bg = world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs[0].default_value = (0.14, 0.15, 0.17, 1.0)
        bg.inputs[1].default_value = 0.9


def add_studio_lights(center, radius):
    lights = [
        ("Key", "AREA", (radius * 2.2, -radius * 2.2, radius * 2.0), (1.0, 0.95, 0.88), 320.0 * radius * radius, radius * 1.4),
        ("Fill", "AREA", (-radius * 2.4, -radius * 1.4, radius * 1.2), (0.72, 0.82, 1.0), 110.0 * radius * radius, radius * 1.8),
        ("Rim", "AREA", (0.0, radius * 2.6, radius * 1.8), (1.0, 0.85, 0.65), 260.0 * radius * radius, radius * 1.5),
    ]
    for name, ltype, offset, color, energy, size in lights:
        ldata = bpy.data.lights.new(name=name, type=ltype)
        ldata.energy = energy
        ldata.color = color
        if ltype == "AREA":
            ldata.size = size
        obj = bpy.data.objects.new(name=name, object_data=ldata)
        bpy.context.collection.objects.link(obj)
        obj.location = center + mathutils.Vector(offset)
        direction = center - obj.location
        obj.rotation_euler = direction.to_track_quat("-Z", "Y").to_euler()


def mesh_bounds_and_stats():
    mn = mathutils.Vector((1e9, 1e9, 1e9))
    mx = mathutils.Vector((-1e9, -1e9, -1e9))
    total_verts = 0
    total_tris = 0
    meshes = [o for o in bpy.context.scene.objects if o.type == "MESH"]
    for o in meshes:
        mesh = o.data
        total_verts += len(mesh.vertices)
        mesh.calc_loop_triangles()
        total_tris += len(mesh.loop_triangles)
        for v in mesh.vertices:
            w = o.matrix_world @ v.co
            mn.x = min(mn.x, w.x)
            mn.y = min(mn.y, w.y)
            mn.z = min(mn.z, w.z)
            mx.x = max(mx.x, w.x)
            mx.y = max(mx.y, w.y)
            mx.z = max(mx.z, w.z)
    return mn, mx, total_verts, total_tris, len(meshes)


def composite_2x2(paths, out_path):
    # Pure Blender image compositor (no external PIL required inside Blender!)
    imgs = [bpy.data.images.load(str(p)) for p in paths]
    w, h = imgs[0].size
    out = bpy.data.images.new("Turnaround", width=w * 2, height=h * 2, alpha=False)
    buf = [0.0] * (w * 2 * h * 2 * 4)
    # Placements: TL=0, TR=1, BL=2, BR=3 (Blender image origin is bottom-left)
    offsets = [(0, h), (w, h), (0, 0), (w, 0)]
    for img, (ox, oy) in zip(imgs, offsets):
        px = list(img.pixels)
        for row in range(h):
            src_start = row * w * 4
            dst_start = ((oy + row) * (w * 2) + ox) * 4
            buf[dst_start : dst_start + w * 4] = px[src_start : src_start + w * 4]
    out.pixels.foreach_set(buf)
    out.filepath_raw = str(out_path)
    out.file_format = "PNG"
    out.save()
    for img in imgs:
        bpy.data.images.remove(img)
    bpy.data.images.remove(out)


def render_hero_turnaround(glb_path: Path, out_dir: Path):
    clear_scene()
    setup_render(640, 400, samples=28)
    bpy.ops.import_scene.gltf(filepath=str(glb_path))
    mn, mx, verts, tris, mesh_count = mesh_bounds_and_stats()
    size = mx - mn
    center = (mn + mx) * 0.5
    radius = max(size.length * 0.5, 0.25)

    # Ground shadow-catcher matte floor plane
    bpy.ops.mesh.primitive_plane_add(size=radius * 8.0, location=(center.x, center.y, mn.z - 0.002))
    floor = bpy.context.active_object
    fmat = bpy.data.materials.new("FloorMat")
    fmat.use_nodes = True
    bsdf = fmat.node_tree.nodes.get("Principled BSDF")
    if bsdf:
        bsdf.inputs["Base Color"].default_value = (0.10, 0.11, 0.12, 1.0)
        bsdf.inputs["Roughness"].default_value = 0.85
    floor.data.materials.append(fmat)

    add_studio_lights(center, radius)

    cam_data = bpy.data.cameras.new("Cam")
    cam_data.lens = 55.0
    cam_obj = bpy.data.objects.new("Cam", cam_data)
    bpy.context.collection.objects.link(cam_obj)
    bpy.context.scene.camera = cam_obj

    # 4 angles around Blender +Z up: front (-Y), 3/4 front-right, side (+X), rear (+Y)
    angles_deg = [(-90.0, 12.0), (-45.0, 16.0), (0.0, 10.0), (135.0, 16.0)]
    dist = radius * 2.55
    tmp_views = []
    stem = glb_path.stem
    for idx, (az_deg, el_deg) in enumerate(angles_deg):
        az = math.radians(az_deg)
        el = math.radians(el_deg)
        eye = center + mathutils.Vector((
            dist * math.cos(el) * math.cos(az),
            dist * math.cos(el) * math.sin(az),
            dist * math.sin(el),
        ))
        cam_obj.location = eye
        cam_obj.rotation_euler = (center - eye).to_track_quat("-Z", "Y").to_euler()
        vp = out_dir / f"{stem}_view{idx}.png"
        bpy.context.scene.render.filepath = str(vp)
        bpy.ops.render.render(write_still=True)
        tmp_views.append(vp)

    sheet_path = out_dir / f"{stem}_turnaround.png"
    composite_2x2(tmp_views, sheet_path)
    for vp in tmp_views:
        if vp.exists():
            vp.unlink()

    return {
        "file": str(glb_path),
        "turnaround": str(sheet_path),
        "meshes": mesh_count,
        "verts": verts,
        "tris": tris,
        "size_blender_xyz": [round(size.x, 4), round(size.y, 4), round(size.z, 4)],
        "min_blender_xyz": [round(mn.x, 4), round(mn.y, 4), round(mn.z, 4)],
        "max_blender_xyz": [round(mx.x, 4), round(mx.y, 4), round(mx.z, 4)],
    }


def main():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    in_dir = Path(argv[0]) if len(argv) >= 1 else Path("/data/nocturne-scratch/w7-models/raw")
    out_dir = Path(argv[1]) if len(argv) >= 2 else Path("/data/nocturne-scratch/w7-models/turnarounds")
    out_dir.mkdir(parents=True, exist_ok=True)
    report = []
    for glb in sorted(in_dir.glob("*_game.glb")):
        print("Inspecting:", glb)
        report.append(render_hero_turnaround(glb, out_dir))
    (out_dir / "colab_heroes_report.json").write_text(json.dumps(report, indent=2) + "\n")
    print("Done! Report written to", out_dir / "colab_heroes_report.json")


if __name__ == "__main__":
    main()
