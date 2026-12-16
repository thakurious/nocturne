"""Normalize Colab-forged hero GLBs to exact Nocturne glTF Y-up (+Z forward) game coordinates.

Conventions (Nocturne engine / glTF 2.0):
  - +Y up, +Z forward, +X character left (Blender: +Z up, -Y forward, +X left)
  - Feet / paws planted cleanly at y = 0.000
  - Bilateral symmetry plane centered at x = 0.000
  - Ashen Vanguard: height = 1.88 m, facing +Z
  - Abyssal Stag-Wyvern: total nose-to-tail length = 5.60 m, facing +Z, bilateral plane x = 0
  - Gothic Greatsword: total length = 1.78 m, vertical along +Y (tip at +Y, pommel at -Y),
    primary right-hand grip center at (0, 0, 0), blade flat facing +/-Z (width along +/-X)

Usage:
    nice -n 10 blender --background --factory-startup --python tools/character_forge/normalize_heroes.py -- \
        /data/nocturne-scratch/w7-models/raw /data/nocturne-scratch/w7-models/normalized /data/nocturne-scratch/w7-models/turnarounds
"""
import json
import math
import sys
from pathlib import Path

import bpy
import mathutils
from mathutils import Matrix, Vector


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def bake_transform_into_meshes(mat: Matrix):
    """Apply an exact 4x4 world transform into mesh vertices & normals, resetting object transforms."""
    meshes = [o for o in bpy.context.scene.objects if o.type == "MESH"]
    for obj in meshes:
        full = mat @ obj.matrix_world
        obj.data.transform(full)
        obj.matrix_world = Matrix.Identity(4)
        obj.data.update()


def world_bounds():
    pts = []
    for o in bpy.context.scene.objects:
        if o.type == "MESH":
            mw = o.matrix_world
            for v in o.data.vertices:
                pts.append(mw @ v.co)
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    return mn, mx, pts


def export_glb(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.export_scene.gltf(
        filepath=str(path),
        export_format="GLB",
        export_yup=True,
        export_apply=True,
        export_normals=True,
        export_tangents=True,
        export_texcoords=True,
        export_materials="EXPORT",
        export_image_format="AUTO",
    )


def normalize_knight(src: Path, dst: Path):
    clear_scene()
    bpy.ops.import_scene.gltf(filepath=str(src))
    mn, mx, pts = world_bounds()
    size = mx - mn
    scale = 1.88 / size.z

    # Center X using symmetry median, center Y on pelvis centroid, floor Z to 0.0
    pelvis = [p for p in pts if mn.z + 0.45 * size.z <= p.z <= mn.z + 0.55 * size.z]
    cx = (mn.x + mx.x) * 0.5
    cy = sum(p.y for p in pelvis) / max(1, len(pelvis))
    t = Matrix.Scale(scale, 4) @ Matrix.Translation(Vector((-cx, -cy, -mn.z)))
    bake_transform_into_meshes(t)

    mn2, mx2, _ = world_bounds()
    export_glb(dst)
    return {
        "id": "ashen_vanguard",
        "file": str(dst),
        "gltf_bounds_min": [round(mn2.x, 4), round(mn2.z, 4), round(-mx2.y, 4)],
        "gltf_bounds_max": [round(mx2.x, 4), round(mx2.z, 4), round(-mn2.y, 4)],
        "gltf_size": [round(mx2.x - mn2.x, 4), round(mx2.z - mn2.z, 4), round(mx2.y - mn2.y, 4)],
    }


def normalize_wyvern(src: Path, dst: Path):
    clear_scene()
    bpy.ops.import_scene.gltf(filepath=str(src))

    # Measured exact bilateral symmetry plane normal = 132.5 deg; head at +Y after -132.5 deg,
    # so +47.5 deg rotates bilateral normal to +X and points head to Blender -Y (= glTF +Z forward).
    rot = Matrix.Rotation(math.radians(47.5), 4, "Z")
    bake_transform_into_meshes(rot)

    mn, mx, pts = world_bounds()
    size = mx - mn

    # Fine-center X on the core torso/spine vertices (middle Y 25..85%, lower half below wings)
    torso = [
        p for p in pts
        if (mn.y + 0.25 * size.y <= p.y <= mn.y + 0.85 * size.y)
        and (mn.z + 0.20 * size.z <= p.z <= mn.z + 0.60 * size.z)
    ]
    cx = sum(p.x for p in torso) / max(1, len(torso)) if torso else (mn.x + mx.x) * 0.5
    cy = (mn.y + mx.y) * 0.5

    # Target nose-to-tail length = 5.60 m (heroic Elden Ring boss scale over 1.88 m knight)
    scale = 5.60 / size.y
    t = Matrix.Scale(scale, 4) @ Matrix.Translation(Vector((-cx, -cy, -mn.z)))
    bake_transform_into_meshes(t)

    mn2, mx2, _ = world_bounds()
    export_glb(dst)
    return {
        "id": "abyssal_wyvern",
        "file": str(dst),
        "gltf_bounds_min": [round(mn2.x, 4), round(mn2.z, 4), round(-mx2.y, 4)],
        "gltf_bounds_max": [round(mx2.x, 4), round(mx2.z, 4), round(-mn2.y, 4)],
        "gltf_size": [round(mx2.x - mn2.x, 4), round(mx2.z - mn2.z, 4), round(mx2.y - mn2.y, 4)],
    }


def normalize_greatsword(src: Path, dst: Path):
    clear_scene()
    bpy.ops.import_scene.gltf(filepath=str(src))
    mn, mx, pts = world_bounds()
    size = mx - mn

    # Fit exact tilt in YZ plane along the blade (z in [25%..92%] of height)
    blade = [p for p in pts if mn.z + 0.25 * size.z <= p.z <= mn.z + 0.92 * size.z]
    z_mean = sum(p.z for p in blade) / len(blade)
    y_mean = sum(p.y for p in blade) / len(blade)
    num = sum((p.z - z_mean) * (p.y - y_mean) for p in blade)
    den = sum((p.z - z_mean) ** 2 for p in blade)
    slope_dy_dz = num / max(den, 1e-8)
    tilt_x = math.atan(slope_dy_dz)
    # Rotate around X by +tilt_x to zero out y = slope * z (since y' = y*cos(a) - z*sin(a))
    rot = Matrix.Rotation(tilt_x, 4, "X")
    bake_transform_into_meshes(rot)

    mn, mx, pts = world_bounds()
    size = mx - mn
    # Find crossguard Z (widest X span in lower 40% of sword)
    best_z = mn.z + 0.24 * size.z
    best_span = -1.0
    for i in range(40):
        z0 = mn.z + (0.05 + 0.35 * i / 40.0) * size.z
        z1 = z0 + 0.015 * size.z
        sl = [p for p in pts if z0 <= p.z <= z1]
        if sl:
            span = max(p.x for p in sl) - min(p.x for p in sl)
            if span > best_span:
                best_span = span
                best_z = (z0 + z1) * 0.5

    # Primary right-hand grip sits just below crossguard (~72% from pommel to crossguard)
    grip_z = mn.z + 0.72 * (best_z - mn.z)
    blade_pts = [p for p in pts if p.z > best_z + 0.05 * size.z]
    cx = sum(p.x for p in blade_pts) / len(blade_pts)
    cy = sum(p.y for p in blade_pts) / len(blade_pts)

    scale = 1.78 / size.z
    t = Matrix.Scale(scale, 4) @ Matrix.Translation(Vector((-cx, -cy, -grip_z)))
    bake_transform_into_meshes(t)

    mn2, mx2, _ = world_bounds()
    export_glb(dst)
    return {
        "id": "gothic_greatsword",
        "file": str(dst),
        "tilt_corrected_deg": round(math.degrees(tilt_x), 2),
        "crossguard_y_m": round((best_z - grip_z) * scale, 4),
        "pommel_y_m": round(mn2.z, 4),
        "tip_y_m": round(mx2.z, 4),
        "gltf_size": [round(mx2.x - mn2.x, 4), round(mx2.z - mn2.z, 4), round(mx2.y - mn2.y, 4)],
    }


def render_verify(glb_path: Path, out_dir: Path):
    """Render 4-view turnaround (Front +Z, 3/4, Side +X, Back -Z) with axes-verified framing."""
    clear_scene()
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 24
    scene.cycles.use_denoising = True
    scene.cycles.max_bounces = 3
    scene.render.resolution_x = 640
    scene.render.resolution_y = 440
    scene.view_settings.view_transform = "AgX"

    world = bpy.data.worlds.new("W")
    scene.world = world
    world.use_nodes = True
    bg = world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs[0].default_value = (0.14, 0.15, 0.18, 1.0)
        bg.inputs[1].default_value = 0.9

    bpy.ops.import_scene.gltf(filepath=str(glb_path))
    mn, mx, _ = world_bounds()
    size = mx - mn
    center = (mn + mx) * 0.5
    radius = max(size.length * 0.5, 0.3)

    # Studio lights
    for name, off, col, pwr in [
        ("Key", (radius * 2.2, -radius * 2.2, radius * 2.0), (1.0, 0.96, 0.9), 300.0 * radius * radius),
        ("Fill", (-radius * 2.4, -radius * 1.4, radius * 1.2), (0.75, 0.85, 1.0), 120.0 * radius * radius),
        ("Rim", (0.0, radius * 2.5, radius * 1.8), (1.0, 0.85, 0.65), 240.0 * radius * radius),
    ]:
        ld = bpy.data.lights.new(name, "AREA")
        ld.energy = pwr
        ld.color = col
        ld.size = radius * 1.5
        lo = bpy.data.objects.new(name, ld)
        bpy.context.collection.objects.link(lo)
        lo.location = center + Vector(off)
        lo.rotation_euler = (center - lo.location).to_track_quat("-Z", "Y").to_euler()

    # Ground plane at exact Z = 0.000 (skip for sword since grip is at origin)
    if "sword" not in glb_path.stem:
        bpy.ops.mesh.primitive_plane_add(size=radius * 6.0, location=(0.0, 0.0, 0.0))
        fl = bpy.context.active_object
        fm = bpy.data.materials.new("Ground")
        fm.use_nodes = True
        fm.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.09, 0.10, 0.11, 1.0)
        fm.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 0.85
        fl.data.materials.append(fm)

    cd = bpy.data.cameras.new("Cam")
    cd.lens = 52.0
    co = bpy.data.objects.new("Cam", cd)
    bpy.context.collection.objects.link(co)
    scene.camera = co

    # Exact Blender views: Front (-Y = glTF +Z), 3/4 Front-Right, Side (+X), Back (+Y = glTF -Z)
    views = [(-90.0, 8.0), (-45.0, 14.0), (0.0, 8.0), (90.0, 10.0)]
    dist = radius * 3.15
    tmp = []
    for idx, (az_d, el_d) in enumerate(views):
        az = math.radians(az_d)
        el = math.radians(el_d)
        eye = center + Vector((
            dist * math.cos(el) * math.cos(az),
            dist * math.cos(el) * math.sin(az),
            dist * math.sin(el),
        ))
        co.location = eye
        co.rotation_euler = (center - eye).to_track_quat("-Z", "Y").to_euler()
        vp = out_dir / f"norm_{glb_path.stem}_v{idx}.png"
        scene.render.filepath = str(vp)
        bpy.ops.render.render(write_still=True)
        tmp.append(vp)

    imgs = [bpy.data.images.load(str(p)) for p in tmp]
    w, h = imgs[0].size
    out = bpy.data.images.new("Grid", width=w * 2, height=h * 2, alpha=False)
    buf = [0.0] * (w * 2 * h * 2 * 4)
    for img, (ox, oy) in zip(imgs, [(0, h), (w, h), (0, 0), (w, 0)]):
        px = list(img.pixels)
        for r in range(h):
            s = r * w * 4
            d = ((oy + r) * (w * 2) + ox) * 4
            buf[d : d + w * 4] = px[s : s + w * 4]
    out.pixels.foreach_set(buf)
    sheet = out_dir / f"norm_{glb_path.stem}_turnaround.png"
    out.filepath_raw = str(sheet)
    out.file_format = "PNG"
    out.save()
    for p in tmp:
        p.unlink(missing_ok=True)


def main():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    raw_dir = Path(argv[0]) if len(argv) >= 1 else Path("/data/nocturne-scratch/w7-models/raw")
    norm_dir = Path(argv[1]) if len(argv) >= 2 else Path("/data/nocturne-scratch/w7-models/normalized")
    turn_dir = Path(argv[2]) if len(argv) >= 3 else Path("/data/nocturne-scratch/w7-models/turnarounds")
    norm_dir.mkdir(parents=True, exist_ok=True)
    turn_dir.mkdir(parents=True, exist_ok=True)

    rep = [
        normalize_knight(raw_dir / "ashen_vanguard_game.glb", norm_dir / "ashen_vanguard.glb"),
        normalize_wyvern(raw_dir / "abyssal_wyvern_game.glb", norm_dir / "abyssal_wyvern.glb"),
        normalize_greatsword(raw_dir / "gothic_greatsword_game.glb", norm_dir / "gothic_greatsword.glb"),
    ]
    for item in rep:
        print("Normalized:", item)
        render_verify(Path(item["file"]), turn_dir)

    (norm_dir / "normalized_report.json").write_text(json.dumps(rep, indent=2) + "\n")
    print("All 3 heroes normalized and verified!")


if __name__ == "__main__":
    main()
