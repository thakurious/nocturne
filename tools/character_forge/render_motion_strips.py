"""W8-2A: Headless Blender 5.3 Cycles 12-frame (4x3) motion contact-sheet verifier.

Renders 3 sequential 4x3 motion strips into `/data/nocturne-scratch/w8-mocap-audit/`:
  1. warrior_sword_attack_strip.png   — 12 sequential frames of `Sword_Attack_RM`
  2. warrior_roll_strip.png           — 12 sequential frames of `Roll_RM`
  3. wyvern_roar_and_pounce_strip.png — 6 frames of `Wyvern_Roar_WingFlare` +
                                        6 frames of `Wyvern_WingPounce_Leap`

Usage:
    nice -n 10 blender --background --factory-startup --python tools/character_forge/render_motion_strips.py
"""
from __future__ import annotations

import math
import sys
from pathlib import Path
from typing import List, Tuple

import bpy
from mathutils import Vector

WARRIOR_MOCAP = Path("/data/nocturne-scratch/w7-models/rigged/ashen_vanguard_mocap.glb")
WYVERN_MOCAP = Path("/data/nocturne-scratch/w7-models/rigged/abyssal_wyvern_mocap.glb")
OUT_DIR = Path("/data/nocturne-scratch/w8-mocap-audit")

TILE_W = 480
TILE_H = 360
COLS = 4
ROWS = 3
TARGET_FPS = 30


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.fps = TARGET_FPS
    scene.render.fps_base = 1.0
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 20
    scene.cycles.use_denoising = True
    scene.cycles.max_bounces = 3
    scene.render.resolution_x = TILE_W
    scene.render.resolution_y = TILE_H
    scene.render.resolution_percentage = 100
    scene.view_settings.view_transform = "AgX"

    world = bpy.data.worlds.new("AuditWorld")
    scene.world = world
    world.use_nodes = True
    bg = world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs[0].default_value = (0.11, 0.12, 0.15, 1.0)
        bg.inputs[1].default_value = 0.95


def make_checker_floor(size: float, scale: float):
    bpy.ops.mesh.primitive_plane_add(size=size, location=(0.0, 0.0, 0.0))
    fl = bpy.context.active_object
    fl.name = "AuditFloor"
    fm = bpy.data.materials.new("CheckerFloor")
    fm.use_nodes = True
    nt = fm.node_tree
    bsdf = nt.nodes["Principled BSDF"]
    bsdf.inputs["Roughness"].default_value = 0.85
    tex_coord = nt.nodes.new("ShaderNodeTexCoord")
    checker = nt.nodes.new("ShaderNodeTexChecker")
    checker.inputs["Scale"].default_value = scale
    checker.inputs["Color1"].default_value = (0.10, 0.11, 0.13, 1.0)
    checker.inputs["Color2"].default_value = (0.16, 0.17, 0.20, 1.0)
    nt.links.new(tex_coord.outputs["Object"], checker.inputs["Vector"])
    nt.links.new(checker.outputs["Color"], bsdf.inputs["Base Color"])
    fl.data.materials.append(fm)


def create_rig_lights_and_cam(radius: float):
    lights = []
    for name, off, col, pwr in [
        ("Key", (radius * 2.4, -radius * 2.0, radius * 2.2), (1.0, 0.96, 0.90), 340.0 * radius * radius),
        ("Fill", (-radius * 2.4, -radius * 1.2, radius * 1.4), (0.74, 0.85, 1.0), 140.0 * radius * radius),
        ("Rim", (0.0, radius * 2.6, radius * 2.0), (1.0, 0.86, 0.68), 240.0 * radius * radius),
    ]:
        ld = bpy.data.lights.new(name, "AREA")
        ld.energy = pwr
        ld.color = col
        ld.size = radius * 1.4
        lo = bpy.data.objects.new(name, ld)
        bpy.context.collection.objects.link(lo)
        lights.append((lo, Vector(off)))

    cd = bpy.data.cameras.new("AuditCam")
    cd.lens = 45.0
    co = bpy.data.objects.new("AuditCam", cd)
    bpy.context.collection.objects.link(co)
    bpy.context.scene.camera = co
    return co, lights


def aim_rig(cam, lights, focus: Vector, radius: float, az_deg: float, el_deg: float, dist_mul: float):
    az = math.radians(az_deg)
    el = math.radians(el_deg)
    dist = radius * dist_mul
    eye = focus + Vector((
        dist * math.cos(el) * math.cos(az),
        dist * math.cos(el) * math.sin(az),
        dist * math.sin(el),
    ))
    cam.location = eye
    cam.rotation_euler = (focus - eye).to_track_quat("-Z", "Y").to_euler()
    for lo, off in lights:
        lo.location = focus + off
        lo.rotation_euler = (focus - lo.location).to_track_quat("-Z", "Y").to_euler()


def evaluated_mesh_bounds() -> Tuple[Vector, Vector]:
    pts = []
    depsgraph = bpy.context.evaluated_depsgraph_get()
    for o in bpy.context.scene.objects:
        # Exclude the floor AND Blender's hidden glTF bone-shape Icosphere!
        if o.type == "MESH" and o.name != "AuditFloor" and not o.name.startswith("Icosphere"):
            if o.hide_render or o.hide_viewport:
                continue
            ev = o.evaluated_get(depsgraph)
            m = ev.to_mesh()
            for v in m.vertices:
                pts.append(ev.matrix_world @ v.co)
            ev.to_mesh_clear()
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    return mn, mx


def bind_action(arm: bpy.types.Object, clip_name: str) -> Tuple[int, int]:
    act = bpy.data.actions.get(clip_name)
    if act is None:
        raise RuntimeError(f"Action '{clip_name}' not found! Available: {[a.name for a in bpy.data.actions]}")
    if arm.animation_data is None:
        arm.animation_data_create()
    arm.animation_data.action = act
    if hasattr(act, "slots") and len(act.slots) > 0:
        arm.animation_data.action_slot = act.slots[0]
    f0 = int(round(act.frame_range[0]))
    f1 = int(round(act.frame_range[1]))
    return f0, f1


def composite_grid(tile_paths: List[Path], out_path: Path, cols: int = COLS, rows: int = ROWS):
    assert len(tile_paths) == cols * rows
    imgs = [bpy.data.images.load(str(p)) for p in tile_paths]
    w, h = imgs[0].size
    W = w * cols
    H = h * rows
    out = bpy.data.images.new("MotionStrip", width=W, height=H, alpha=False)
    buf = [0.0] * (W * H * 4)

    # Place tile 0 at top-left, reading left-to-right, top-to-bottom!
    # Blender image buffer row 0 is at the BOTTOM.
    for idx, img in enumerate(imgs):
        c = idx % cols
        r_top = idx // cols
        r_bot = (rows - 1) - r_top
        ox = c * w
        oy = r_bot * h
        px = list(img.pixels)
        for y in range(h):
            s = y * w * 4
            d = ((oy + y) * W + ox) * 4
            buf[d : d + w * 4] = px[s : s + w * 4]

    out.pixels.foreach_set(buf)
    out.filepath_raw = str(out_path)
    out.file_format = "PNG"
    out.save()
    for img in imgs:
        bpy.data.images.remove(img)
    bpy.data.images.remove(out)
    for p in tile_paths:
        p.unlink(missing_ok=True)
    print(f"Wrote motion strip: {out_path} ({W}x{H})")


def render_strip(
    glb_path: Path,
    out_png: Path,
    segments: List[Tuple[str, int, float, float, float]],
    base_radius: float,
    fixed_z_focus: float,
    floor_size: float,
    floor_checker_scale: float,
):
    """Render a 12-frame (4x3) contact sheet from one or more (clip_name, n_samples, az_deg, el_deg, dist_mul) segments."""
    clear_scene()
    bpy.ops.import_scene.gltf(filepath=str(glb_path))
    arm = next(o for o in bpy.data.objects if o.type == "ARMATURE")
    make_checker_floor(size=floor_size, scale=floor_checker_scale)
    cam, lights = create_rig_lights_and_cam(base_radius)

    tiles: List[Path] = []
    tile_idx = 0
    for clip_name, n_samples, az_deg, el_deg, dist_mul in segments:
        f0, f1 = bind_action(arm, clip_name)
        for i in range(n_samples):
            frac = i / max(n_samples - 1, 1)
            frame = int(round(f0 + frac * (f1 - f0)))
            bpy.context.scene.frame_set(frame)
            bpy.context.view_layer.update()

            mn, mx = evaluated_mesh_bounds()
            pelvis_w = arm.matrix_world @ arm.pose.bones["pelvis"].matrix.to_translation()
            # Track character's true body center and expand camera distance gently on
            # tall rear-up / leap poses so antlers, wings, and feet never clip!
            focus = Vector((
                0.5 * (mn.x + mx.x),
                0.5 * (mn.y + mx.y),
                max(fixed_z_focus * 0.7, 0.5 * (mn.z + mx.z)),
            ))
            frame_radius = max(base_radius, 0.54 * (mx - mn).length)
            aim_rig(cam, lights, focus, frame_radius, az_deg, el_deg, dist_mul)

            tp = out_png.parent / f"_{out_png.stem}_t{tile_idx:02d}.png"
            bpy.context.scene.render.filepath = str(tp)
            bpy.ops.render.render(write_still=True)
            tiles.append(tp)
            print(
                f"  [{out_png.stem}] tile {tile_idx:02d} {clip_name} f={frame}/{f1} "
                f"min_z={mn.z:+.3f} max_z={mx.z:+.3f} pelvis_y={pelvis_w.y:+.2f}"
            )
            tile_idx += 1

    composite_grid(tiles, out_png, COLS, ROWS)


def main():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    only = argv[0] if argv else "all"
    OUT_DIR.mkdir(parents=True, exist_ok=True)

    # Note: In Blender, Ashen Vanguard & Wyvern face +Y (glTF -Z).
    # az=35 deg is front-right 3/4 view; az=15 deg is near-side 3/4 view showing forward travel & limb silhouette!
    if only in ("all", "warrior_attack"):
        render_strip(
            WARRIOR_MOCAP,
            OUT_DIR / "warrior_sword_attack_strip.png",
            segments=[("Sword_Attack_RM", 12, 32.0, 14.0, 3.1)],
            base_radius=1.05,
            fixed_z_focus=0.92,
            floor_size=24.0,
            floor_checker_scale=24.0,
        )

    if only in ("all", "warrior_roll"):
        render_strip(
            WARRIOR_MOCAP,
            OUT_DIR / "warrior_roll_strip.png",
            segments=[("Roll_RM", 12, 18.0, 14.0, 3.1)],
            base_radius=1.05,
            fixed_z_focus=0.78,
            floor_size=36.0,
            floor_checker_scale=36.0,
        )

    if only in ("all", "wyvern"):
        render_strip(
            WYVERN_MOCAP,
            OUT_DIR / "wyvern_roar_and_pounce_strip.png",
            segments=[
                ("Wyvern_Roar_WingFlare", 6, 38.0, 14.0, 2.85),
                ("Wyvern_WingPounce_Leap", 6, 16.0, 14.0, 3.05),
            ],
            base_radius=2.95,
            fixed_z_focus=1.65,
            floor_size=48.0,
            floor_checker_scale=24.0,
        )

    print("\nW8-2A render_motion_strips.py finished cleanly!")


if __name__ == "__main__":
    main()
