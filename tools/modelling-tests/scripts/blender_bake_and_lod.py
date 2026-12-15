"""
Tier-1 items 3 and 4 (partial): Blender 5.3 headless.

Run with (CPU bake/render, no GPU lock needed):
  nice -n 10 blender -b --python scripts/blender_bake_and_lod.py -- <workspace_dir>

Steps:
  1. Import the build123d high-poly (test_part_fine.stl, tessellation tol 0.02mm).
  2. Build LOD1 (~30%) and LOD2 (~10%) with Blender's Decimate modifier (collapse type),
     from the coarse build123d tessellation as the base, since that's closer to a real
     low-poly starting point than decimating the fine mesh.
  3. UV-unwrap the low-poly (LOD1) with Blender's Smart UV Project (xatlas is tested
     separately in uv_lod_test.py; this script's unwrap is the one the bake uses).
  4. Bake normal, AO and curvature(pointiness) maps from high-poly to low-poly with
     Cycles on CPU, capped at 4 threads, 512x512, modest samples.
  5. Build a QuadriFlow remesh of the high-poly for comparison (also item 4).
  6. Build the "current style" comparison part: boxes + a cylinder + ONE uniform
     bevel modifier, flat material, no bakes -- the style DIAGNOSIS.md criticizes.
  7. Save everything to a .blend for the render script to load, and dump timing/
     memory stats to JSON.
"""
import bpy
import sys
import time
import json
import os
import resource
from pathlib import Path

argv = sys.argv
argv = argv[argv.index("--") + 1:] if "--" in argv else []
WORK = Path(argv[0]) if argv else Path("/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/tools/modelling-tests")
OUT = WORK / "out" / "blender"
OUT.mkdir(parents=True, exist_ok=True)
CAD = WORK / "out" / "cad_part"

timings = {}


def tic():
    return time.perf_counter()


def tock(t0):
    return time.perf_counter() - t0


def peak_mem_mb():
    return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024.0


bpy.ops.wm.read_factory_settings(use_empty=True)

# cap Cycles/Blender CPU threads at 4 per the machine-courtesy rule (must be
# set AFTER read_factory_settings, which otherwise resets it back to 0/auto)
bpy.context.scene.render.threads_mode = 'FIXED'
bpy.context.scene.render.threads = 4

# ---------------------------------------------------------------------------
# 1. Import the build123d high-poly (fine STL) and coarse STL (base for LODs)
# ---------------------------------------------------------------------------
t0 = tic()
bpy.ops.wm.stl_import(filepath=str(CAD / "test_part_fine.stl"))
highpoly = bpy.context.selected_objects[0]
highpoly.name = "HighPoly"
# Smooth-shade the high-poly BEFORE baking. First attempt skipped this: the
# high-poly is only 9954 tris over continuously curved surfaces (the loft,
# the fillets), so its own flat per-face normals are faceted, and a normal
# bake transfers that faceting onto the low-poly's normal map verbatim --
# the low-poly then LOOKS faceted in a shaded render even though its own
# geometry was correctly smooth-shaded. Baking normals is supposed to hide
# low-poly facets by carrying the high-poly's smooth surface, not replace
# them with the high-poly's own facets.
bpy.context.view_layer.objects.active = highpoly
highpoly.select_set(True)
bpy.ops.object.shade_smooth_by_angle(angle=0.959931)  # 55 degrees, same as LOD1
highpoly.select_set(False)
timings["import_highpoly_s"] = tock(t0)
timings["highpoly_tris"] = len(highpoly.data.polygons)
print(f"HighPoly imported: {len(highpoly.data.polygons)} tris in {timings['import_highpoly_s']:.3f}s")

t0 = tic()
bpy.ops.wm.stl_import(filepath=str(CAD / "test_part_coarse.stl"))
coarse = bpy.context.selected_objects[0]
coarse.name = "CoarseBase"
timings["import_coarse_s"] = tock(t0)
timings["coarse_tris"] = len(coarse.data.polygons)
print(f"CoarseBase imported: {len(coarse.data.polygons)} tris")

# scale mm -> m for sane Blender units (build123d part was authored in mm)
for ob in (highpoly, coarse):
    ob.scale = (0.001, 0.001, 0.001)
    bpy.context.view_layer.objects.active = ob
    ob.select_set(True)
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    ob.select_set(False)

# ---------------------------------------------------------------------------
# 2. LOD1 (~30%) and LOD2 (~10%) via Decimate (Collapse), from CoarseBase
# ---------------------------------------------------------------------------


def make_lod(src_obj, ratio, name):
    t0 = tic()
    new_obj = src_obj.copy()
    new_obj.data = src_obj.data.copy()
    new_obj.name = name
    bpy.context.collection.objects.link(new_obj)
    mod = new_obj.modifiers.new("Decimate", type='DECIMATE')
    mod.ratio = ratio
    bpy.context.view_layer.objects.active = new_obj
    bpy.ops.object.modifier_apply(modifier=mod.name)
    dt = tock(t0)
    tris = len(new_obj.data.polygons)
    print(f"{name}: ratio={ratio} -> {tris} tris in {dt:.3f}s")
    return new_obj, dt, tris


lod1, lod1_s, lod1_tris = make_lod(coarse, 0.30, "LOD1_30pct")
lod2, lod2_s, lod2_tris = make_lod(coarse, 0.10, "LOD2_10pct")
timings["lod1_s"] = lod1_s
timings["lod1_tris"] = lod1_tris
timings["lod2_s"] = lod2_s
timings["lod2_tris"] = lod2_tris
timings["coarse_base_tris_for_lod"] = len(coarse.data.polygons)

# ---------------------------------------------------------------------------
# QuadriFlow remesh of the high-poly, for comparison (item 4)
# ---------------------------------------------------------------------------
t0 = tic()
qf_obj = highpoly.copy()
qf_obj.data = highpoly.data.copy()
qf_obj.name = "QuadriFlowRemesh"
bpy.context.collection.objects.link(qf_obj)
bpy.context.view_layer.objects.active = qf_obj
qf_obj.select_set(True)
# QuadriFlow needs a strictly manifold mesh with consistent normals; the
# STL import (first attempt) did not guarantee that, and quadriflow_remesh
# failed SILENTLY (printed a Blender "Warning:" to stdout, raised no Python
# exception, left tris unchanged) rather than raising -- a script that only
# catches exceptions will miss this. Clean up explicitly first and verify
# the triangle count actually changed afterwards as the real success check.
bpy.ops.object.mode_set(mode='EDIT')
bpy.ops.mesh.select_all(action='SELECT')
bpy.ops.mesh.remove_doubles(threshold=1e-6)
bpy.ops.mesh.normals_make_consistent(inside=False)
bpy.ops.object.mode_set(mode='OBJECT')
qf_before_tris = len(qf_obj.data.polygons)
qf_error = None
try:
    bpy.ops.object.quadriflow_remesh(target_faces=500, use_mesh_symmetry=False, use_preserve_sharp=True)
    qf_tris = len(qf_obj.data.polygons)
    if qf_tris == qf_before_tris:
        qf_error = "quadriflow_remesh ran without raising but triangle count did not change -- treated as a silent failure"
except Exception as ex:
    qf_error = str(ex)
    qf_tris = len(qf_obj.data.polygons)
timings["quadriflow_s"] = tock(t0)
timings["quadriflow_tris"] = qf_tris
timings["quadriflow_error"] = qf_error
print(f"QuadriFlow: tris={qf_tris} error={qf_error} in {timings['quadriflow_s']:.3f}s")

# Shade LOD1 with auto-smooth (angle-based) so broad flat faces stay flat
# and only the bevel/fillet strips get smooth normals (RUBRIC.md's "Shading"
# category, C2 in the framework). Without this the decimated mesh's own
# triangulation showed through as a faceted/striped pattern in the render --
# not flat-vs-smooth by design, just uninitialized per-face flat shading.
t0 = tic()
bpy.context.view_layer.objects.active = lod1
lod1.select_set(True)
bpy.ops.object.shade_smooth_by_angle(angle=0.959931)  # 55 degrees -- 30
# degrees still left visible facets on the loft's tapered sides: decimating
# the loft to 3008 tris leaves adjacent triangle face normals more than 30
# degrees apart even on what is meant to be a continuously curved surface,
# so a 30-degree threshold classified most of that surface as hard edges.
# This is an LOD-budget/smoothing-angle interaction worth flagging, not a
# one-line fix: a true fix is more triangles on curved regions or a
# custom-normal bake, not just a bigger angle (a bigger angle also risks
# smoothing across edges that should stay sharp, e.g. the pocket chamfer).
lod1.select_set(False)
timings["shade_auto_smooth_s"] = tock(t0)

# ---------------------------------------------------------------------------
# 3. UV-unwrap LOD1 with Smart UV Project
# ---------------------------------------------------------------------------
t0 = tic()
bpy.context.view_layer.objects.active = lod1
lod1.select_set(True)
bpy.ops.object.mode_set(mode='EDIT')
bpy.ops.mesh.select_all(action='SELECT')
bpy.ops.uv.smart_project(angle_limit=66.0, island_margin=0.02)
bpy.ops.object.mode_set(mode='OBJECT')
lod1.select_set(False)
timings["uv_smart_project_s"] = tock(t0)
print(f"UV smart-projected LOD1 in {timings['uv_smart_project_s']:.3f}s")

# ---------------------------------------------------------------------------
# 4. Bake normal, AO, curvature(pointiness) maps, Cycles CPU, 512x512
# ---------------------------------------------------------------------------
scene = bpy.context.scene
scene.render.engine = 'CYCLES'
scene.cycles.device = 'CPU'
scene.cycles.samples = 32
bake_size = 512

# material + image setup on LOD1 for baking
mat = bpy.data.materials.new("BakeMat")
mat.use_nodes = True
lod1.data.materials.clear()
lod1.data.materials.append(mat)
nt = mat.node_tree


def make_bake_image_node(name, is_data=True):
    img = bpy.data.images.new(name, width=bake_size, height=bake_size, alpha=False)
    if is_data:
        img.colorspace_settings.name = 'Non-Color'
    node = nt.nodes.new("ShaderNodeTexImage")
    node.image = img
    node.select = True
    nt.nodes.active = node
    return img, node


bake_mem = {}
bake_times = {}

scene.render.bake.use_selected_to_active = True
scene.render.bake.cage_extrusion = 0.002  # metres, since part scaled to ~0.1m

for pass_type, img_name, is_data in [
    ("NORMAL", "bake_normal", True),
    ("AO", "bake_ao", True),
]:
    t0 = tic()
    img, node = make_bake_image_node(img_name, is_data)
    highpoly.select_set(True)
    lod1.select_set(True)
    bpy.context.view_layer.objects.active = lod1
    try:
        bpy.ops.object.bake(type=pass_type, use_selected_to_active=True, cage_extrusion=0.002, margin=4)
        ok = True
        err = None
    except Exception as ex:
        ok = False
        err = str(ex)
    dt = tock(t0)
    bake_times[pass_type] = dt
    print(f"Bake {pass_type}: ok={ok} err={err} in {dt:.3f}s peak_mem={peak_mem_mb():.0f}MB")
    img.filepath_raw = str(OUT / f"{img_name}.png")
    img.file_format = 'PNG'
    try:
        img.save()
    except Exception as ex:
        print(f"  save failed: {ex}")
    highpoly.select_set(False)
    lod1.select_set(False)
    bake_mem[pass_type] = peak_mem_mb()

# Curvature: Blender has no built-in "curvature" bake pass; approximate with
# the Dirty-Vertex-Color-style Pointiness geometry input baked through an
# Emission shader (the documented workaround), which is a DIFFERENT bake
# TYPE (EMIT, which evaluates the actual shader network) from NORMAL/AO
# (which compute their result directly and mostly ignore the material).
#
# First attempt reused the SAME material/node-tree object that NORMAL and AO
# had already baked into (just adding new nodes to it) and produced a
# uniformly BLACK image -- no error, bake reported ok=True, but every pixel
# was exactly (0,0,0). A fresh, standalone material (built and tested in
# isolation first) with nothing else in its node tree worked immediately
# (confirmed non-zero, 0..1 range) on the same meshes. The working theory is
# that something about the material's prior state after two NORMAL/AO bake
# passes (possibly a bake-session cache tied to that specific material
# datablock) poisoned the third EMIT bake; this was not root-caused further
# since a trivial workaround (fresh material) exists. Logged here because it
# is exactly the kind of silent, no-exception wrong-result a script cannot
# detect without checking pixel statistics, which this script now does.
t0 = tic()
curv_mat = bpy.data.materials.new("CurvatureBakeMat")
curv_mat.use_nodes = True
curv_nt = curv_mat.node_tree
for n in list(curv_nt.nodes):
    curv_nt.nodes.remove(n)
geo_node = curv_nt.nodes.new("ShaderNodeNewGeometry")
emit_node = curv_nt.nodes.new("ShaderNodeEmission")
out_node = curv_nt.nodes.new("ShaderNodeOutputMaterial")
curv_nt.links.new(geo_node.outputs["Pointiness"], emit_node.inputs["Color"])
curv_nt.links.new(emit_node.outputs["Emission"], out_node.inputs["Surface"])
curv_img = bpy.data.images.new("bake_curvature", width=bake_size, height=bake_size, alpha=False)
curv_img.colorspace_settings.name = 'Non-Color'
curv_node = curv_nt.nodes.new("ShaderNodeTexImage")
curv_node.image = curv_img
curv_node.select = True
curv_nt.nodes.active = curv_node

lod1.data.materials.clear()
lod1.data.materials.append(curv_mat)
highpoly.select_set(True)
lod1.select_set(True)
bpy.context.view_layer.objects.active = lod1
try:
    bpy.ops.object.bake(type='EMIT', use_selected_to_active=True, cage_extrusion=0.002, margin=4)
    ok, err = True, None
except Exception as ex:
    ok, err = False, str(ex)
dt = tock(t0)

import numpy as _np
_px = _np.array(curv_img.pixels[:])
curv_stats = {"min": float(_px.min()), "max": float(_px.max()), "mean": float(_px.mean())}
if curv_stats["max"] - curv_stats["min"] < 1e-6:
    err = (err or "") + f" | SUSPECT: baked image is uniform ({curv_stats}), treating as failed content"
    ok = False
bake_times["CURVATURE(pointiness-via-emit)"] = dt
print(f"Bake CURVATURE(pointiness-via-emit): ok={ok} err={err} stats={curv_stats} in {dt:.3f}s")
curv_img.file_format = 'PNG'
# NOTE: img.save() silently wrote an all-zero PNG for this EMIT-type bake
# (confirmed with an external PIL read -- Blender's own in-memory
# img.pixels buffer was correct, 0..1 range, mean ~0.25, but the file on
# disk was all zero bytes, no exception raised). img.save_render() writes
# the correct data. NORMAL and AO above use img.save() and those files ARE
# correct (independently verified) -- this inconsistency appears to be
# specific to EMIT-type bakes with use_selected_to_active in this Blender
# build (5.3.0, 2026-11-10) and was not root-caused further.
try:
    curv_img.save_render(str(OUT / "bake_curvature.png"))
except Exception as ex:
    print(f"  save failed: {ex}")
bake_mem["CURVATURE"] = peak_mem_mb()
timings["curvature_bake_stats"] = curv_stats
timings["curvature_bake_ok"] = ok
highpoly.select_set(False)
lod1.select_set(False)

# put the normal/AO-bearing material back as LOD1's material for the render
# script (it rebuilds the PBR material from the saved PNG files directly,
# so this is just so LOD1 doesn't end up with the throwaway curvature mat)
lod1.data.materials.clear()
lod1.data.materials.append(mat)

timings["bake_times_s"] = bake_times
timings["bake_peak_mem_mb"] = bake_mem
timings["bake_device"] = "CPU"
timings["bake_samples"] = scene.cycles.samples
timings["bake_resolution"] = bake_size
timings["bake_threads"] = scene.render.threads

# ---------------------------------------------------------------------------
# "Current style" comparison part: boxes + cylinder + ONE uniform bevel
# modifier, flat material -- the box-stack style DIAGNOSIS.md criticizes.
# Same rough silhouette/size as the CAD part (a tall grip-like block on a
# wider base block) for a fair side-by-side.
# ---------------------------------------------------------------------------
bpy.ops.mesh.primitive_cube_add(size=1, location=(0, 0, 0.014))
base_box = bpy.context.active_object
base_box.name = "CurrentStyle_Base"
base_box.scale = (0.030, 0.015, 0.014)
bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)

bpy.ops.mesh.primitive_cube_add(size=1, location=(0, 0, 0.028 + 0.0425))
grip_box = bpy.context.active_object
grip_box.name = "CurrentStyle_Grip"
grip_box.scale = (0.015, 0.012, 0.0425)
bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)

# join into one object, then ONE uniform bevel modifier on the whole thing
bpy.ops.object.select_all(action='DESELECT')
base_box.select_set(True)
grip_box.select_set(True)
bpy.context.view_layer.objects.active = base_box
bpy.ops.object.join()
current_style = bpy.context.active_object
current_style.name = "CurrentStyle"
bevel_mod = current_style.modifiers.new("UniformBevel", type='BEVEL')
bevel_mod.width = 0.0008
bevel_mod.segments = 2
bpy.context.view_layer.objects.active = current_style
bpy.ops.object.modifier_apply(modifier=bevel_mod.name)

flat_mat = bpy.data.materials.new("FlatMat")
flat_mat.use_nodes = True
bsdf = flat_mat.node_tree.nodes.get("Principled BSDF")
if bsdf:
    bsdf.inputs["Base Color"].default_value = (0.5, 0.5, 0.52, 1.0)
    bsdf.inputs["Roughness"].default_value = 0.55
current_style.data.materials.append(flat_mat)
timings["current_style_tris"] = len(current_style.data.polygons)
print(f"CurrentStyle built: {timings['current_style_tris']} tris")

# ---------------------------------------------------------------------------
# Save .blend for the render script
# ---------------------------------------------------------------------------
highpoly.hide_render = True
coarse.hide_render = True
bpy.ops.wm.save_as_mainfile(filepath=str(OUT / "scene.blend"))

timings["total_peak_mem_mb"] = peak_mem_mb()
with open(OUT / "bake_timings.json", "w") as f:
    json.dump(timings, f, indent=2)
print(json.dumps(timings, indent=2))
print("DONE bake_and_lod")
