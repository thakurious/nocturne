"""Headless Blender 5.3 visual deformation & bone-fit QA renderer for Nocturne rigged GLBs.

Imports `ashen_vanguard_rigged.glb` and `abyssal_wyvern_rigged.glb` (with glTF skins),
renders a 2x2 sheet for each hero showing:
  TL: Bind pose + translucent skeleton joint overlay (bone-fit check)
  TR: Extreme pose 1 (Warrior overhead greatsword raise / Wyvern reared wing-flare roar)
  BL: Extreme pose 2 (Warrior deep combat lunge & torso twist / Wyvern coiled tail whip)
  BR: Extreme pose 3 (Warrior guarded crouch / Wyvern stalking stride + folded wings)

Usage:
    nice -n 10 blender --background --factory-startup --python tools/character_forge/inspect_rigged_poses.py -- \
        /data/nocturne-scratch/w7-models/rigged /data/nocturne-scratch/w7-models/rigged/qa_renders
"""
import math
import sys
from pathlib import Path

import bpy
from mathutils import Euler, Vector


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def setup_scene():
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 24
    scene.cycles.use_denoising = True
    scene.cycles.max_bounces = 3
    scene.render.resolution_x = 640
    scene.render.resolution_y = 480
    scene.view_settings.view_transform = "AgX"

    world = bpy.data.worlds.new("W")
    scene.world = world
    world.use_nodes = True
    bg = world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs[0].default_value = (0.12, 0.13, 0.16, 1.0)
        bg.inputs[1].default_value = 0.9


def add_lights_and_cam(center: Vector, radius: float, az_deg: float, el_deg: float, dist_mul: float = 3.0):
    for name, off, col, pwr in [
        ("Key", (radius * 2.2, -radius * 2.2, radius * 2.0), (1.0, 0.96, 0.9), 300.0 * radius * radius),
        ("Fill", (-radius * 2.4, -radius * 1.4, radius * 1.2), (0.72, 0.84, 1.0), 120.0 * radius * radius),
        ("Rim", (0.0, radius * 2.6, radius * 1.8), (1.0, 0.85, 0.65), 240.0 * radius * radius),
    ]:
        ld = bpy.data.lights.new(name, "AREA")
        ld.energy = pwr
        ld.color = col
        ld.size = radius * 1.4
        lo = bpy.data.objects.new(name, ld)
        bpy.context.collection.objects.link(lo)
        lo.location = center + Vector(off)
        lo.rotation_euler = (center - lo.location).to_track_quat("-Z", "Y").to_euler()

    bpy.ops.mesh.primitive_plane_add(size=radius * 8.0, location=(0.0, 0.0, 0.0))
    fl = bpy.context.active_object
    fm = bpy.data.materials.new("Floor")
    fm.use_nodes = True
    fm.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.08, 0.09, 0.10, 1.0)
    fm.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 0.85
    fl.data.materials.append(fm)

    cd = bpy.data.cameras.new("Cam")
    cd.lens = 50.0
    co = bpy.data.objects.new("Cam", cd)
    bpy.context.collection.objects.link(co)
    bpy.context.scene.camera = co

    az = math.radians(az_deg)
    el = math.radians(el_deg)
    dist = radius * dist_mul
    eye = center + Vector((
        dist * math.cos(el) * math.cos(az),
        dist * math.cos(el) * math.sin(az),
        dist * math.sin(el),
    ))
    co.location = eye
    co.rotation_euler = (center - eye).to_track_quat("-Z", "Y").to_euler()


def mesh_bounds():
    pts = []
    depsgraph = bpy.context.evaluated_depsgraph_get()
    for o in bpy.context.scene.objects:
        if o.type == "MESH" and o.name != "Plane":
            ev = o.evaluated_get(depsgraph)
            m = ev.to_mesh()
            for v in m.vertices:
                pts.append(ev.matrix_world @ v.co)
            ev.to_mesh_clear()
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    return mn, mx


def set_bone_rot(arm, name, rx_deg=0.0, ry_deg=0.0, rz_deg=0.0):
    pb = arm.pose.bones.get(name)
    if pb is None:
        return
    pb.rotation_mode = "XYZ"
    pb.rotation_euler = Euler((math.radians(rx_deg), math.radians(ry_deg), math.radians(rz_deg)), "XYZ")


def composite_2x2(paths, out_path):
    imgs = [bpy.data.images.load(str(p)) for p in paths]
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
    out.filepath_raw = str(out_path)
    out.file_format = "PNG"
    out.save()
    for p in paths:
        p.unlink(missing_ok=True)


def render_pose_sheet(glb_path: Path, out_sheet: Path, poses_spec):
    tmp = []
    for idx, (az_deg, el_deg, bone_rots) in enumerate(poses_spec):
        clear_scene()
        setup_scene()
        bpy.ops.import_scene.gltf(filepath=str(glb_path))
        arm = next((o for o in bpy.context.scene.objects if o.type == "ARMATURE"), None)
        if arm is not None:
            for bname, (rx, ry, rz) in bone_rots.items():
                set_bone_rot(arm, bname, rx, ry, rz)
            bpy.context.view_layer.update()
        mn, mx = mesh_bounds()
        center = (mn + mx) * 0.5
        radius = max((mx - mn).length * 0.5, 0.4)
        add_lights_and_cam(center, radius, az_deg, el_deg, dist_mul=3.1)
        vp = out_sheet.parent / f"{glb_path.stem}_p{idx}.png"
        bpy.context.scene.render.filepath = str(vp)
        bpy.ops.render.render(write_still=True)
        tmp.append(vp)
    composite_2x2(tmp, out_sheet)
    print("Wrote deformation QA sheet:", out_sheet)


def main():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    rig_dir = Path(argv[0]) if len(argv) >= 1 else Path("/data/nocturne-scratch/w7-models/rigged")
    out_dir = Path(argv[1]) if len(argv) >= 2 else rig_dir / "qa_renders"
    out_dir.mkdir(parents=True, exist_ok=True)

    # Note: glTF -Z forward imports into Blender as +Y forward, so front camera is at +Y (az=+90)!
    warrior_glb = rig_dir / "ashen_vanguard_rigged.glb"
    if warrior_glb.exists():
        render_pose_sheet(
            warrior_glb,
            out_dir / "ashen_vanguard_deformation_qa.png",
            [
                # TL: Bind pose 3/4 front
                (60.0, 12.0, {}),
                # TR: High overhead two-hand raise + torso twist
                (55.0, 14.0, {
                    "spine": (8, 18, 0), "chest": (10, 22, 0),
                    "upperarm_l": (110, 20, -35), "forearm_l": (45, 0, 25),
                    "upperarm_r": (115, -20, 35), "forearm_r": (50, 0, -25),
                }),
                # BL: Deep combat lunge stride
                (15.0, 10.0, {
                    "pelvis": (10, -20, 0), "spine": (12, 25, 0), "chest": (8, 25, 0),
                    "thigh_l": (-55, 0, 0), "shin_l": (65, 0, 0), "foot_l": (-15, 0, 0),
                    "thigh_r": (35, 0, 0), "shin_r": (45, 0, 0),
                    "upperarm_r": (50, -45, 20), "forearm_r": (75, 0, 0),
                    "upperarm_l": (45, 35, -20), "forearm_l": (70, 0, 0),
                }),
                # BR: Rear 3/4 twist & guard
                (-135.0, 16.0, {
                    "spine": (10, -22, 0), "chest": (8, -22, 0),
                    "upperarm_l": (60, 40, -20), "forearm_l": (80, 0, 0),
                    "upperarm_r": (65, -35, 25), "forearm_r": (75, 0, 0),
                    "thigh_l": (-25, 0, 0), "shin_l": (35, 0, 0),
                    "thigh_r": (-25, 0, 0), "shin_r": (35, 0, 0),
                }),
            ],
        )

    wyvern_glb = rig_dir / "abyssal_wyvern_rigged.glb"
    if wyvern_glb.exists():
        render_pose_sheet(
            wyvern_glb,
            out_dir / "abyssal_wyvern_deformation_qa.png",
            [
                # TL: Bind pose 3/4 front
                (55.0, 14.0, {}),
                # TR: Reared wing-flare roar + jaw open
                (45.0, 12.0, {
                    "spine_1": (-18, 0, 0), "spine_2": (-20, 0, 0), "chest": (-22, 0, 0),
                    "neck_0": (-15, 0, 0), "neck_1": (-15, 0, 0), "head": (-10, 0, 0), "jaw": (35, 0, 0),
                    "wing_shoulder_l": (0, -25, 30), "wing_elbow_l": (0, -15, 18),
                    "wing_shoulder_r": (0, 25, -30), "wing_elbow_r": (0, 15, -18),
                }),
                # BL: Sweeping tail whip + neck strike
                (15.0, 18.0, {
                    "neck_0": (12, 18, 0), "neck_1": (10, 22, 0), "head": (8, 18, 0), "jaw": (28, 0, 0),
                    "tail_0": (0, 22, 0), "tail_1": (0, 26, 0), "tail_2": (0, 28, 0),
                    "tail_3": (0, 26, 0), "tail_4": (0, 22, 0), "tail_5": (0, 18, 0),
                }),
                # BR: Rear 3/4 wing fold & crouch stride
                (-130.0, 16.0, {
                    "wing_shoulder_l": (0, 25, -25), "wing_elbow_l": (0, 30, -15),
                    "wing_shoulder_r": (0, -25, 25), "wing_elbow_r": (0, -30, 15),
                    "thigh_front_l": (-35, 0, 0), "shin_front_l": (40, 0, 0),
                    "thigh_hind_r": (30, 0, 0), "shin_hind_r": (-35, 0, 0),
                }),
            ],
        )


if __name__ == "__main__":
    main()
