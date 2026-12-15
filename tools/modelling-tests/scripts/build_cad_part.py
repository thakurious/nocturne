"""
Tier-1 item 1: build123d test part.

Exercises features the project's current tools (forma v0.4.6, the Rust kit) cannot do:
  - a lofted/swept body (a grip-like profile that changes shape along its length)
  - variable-radius fillets at three different radii (1.2 / 0.6 / 0.3 mm, 4:1 span)
  - a filleted JOIN between two separately-built solids (not just a bevel on one solid)
  - a boolean cut pocket with a chamfered rim
  - a pattern of fastener holes (linear + polar)

Run with: venv/bin/python -I scripts/build_cad_part.py
Outputs under out/cad_part/: STEP, two STL tessellations (coarse/fine), timings JSON.

Notes on failures found while writing this (kept for the record, see FEASIBILITY.md):

1. build123d/OCCT fillet fails outright (raises `Standard_Failure`, does not
   silently clamp) if the requested radius is not geometrically valid for the
   edge, so the three radii below were found by trial and error, not read
   from a spec. 2.5 mm failed on the corner edges of an already-rounded
   (RectangleRounded) profile; 1.2 mm works there.

2. Selecting edges from one BuildPart's finished `.part` and reusing that
   edge list on a *different* BuildPart's result (e.g. after a boolean)
   raises `NCollection_IndexedDataMap::FindFromKey` -- the edge objects are
   tied to the specific OCCT shape instance they came from. The fix is to
   select edges *inside* the BuildPart context whose result they belong to.

3. `receiver.edges(Select.LAST)` after an `extrude(..., mode=Mode.SUBTRACT)`
   returned an EMPTY list, even though the subtraction visibly changed the
   part's volume -- `Select.LAST` tracked the (pre-boolean) cutting tool's
   faces, not the new edges the boolean actually produced on the result. Any
   script that assumes `Select.LAST` means "edges created by the last
   boolean" will silently operate on nothing. Selecting by position
   (edges_at_z, filtered by length to exclude the box's own long edges) was
   used instead.

4. Nesting `with Locations((0, 0, 14)):` around a `BuildSketch(Plane.XY.offset(14))`
   (i.e. offsetting the plane AND wrapping it in a Locations translation by
   the same amount) produced a sketch/extrude pair that had NO effect on the
   solid at all: the resulting volume was exactly the un-cut box volume,
   with no exception raised. This is a silent-no-op footgun, not a crash --
   worth flagging because an agent checking only "did it raise?" would miss
   it. Removing the redundant Locations wrapper fixed it.

5. The first attempt tried to fillet the grip's own bottom-cap edges BEFORE
   unioning it onto the receiver, then fillet "the seam" at the same
   location afterwards. That second fillet failed with "There are no
   suitable edges for chamfer or fillet" (confirmed via `max_fillet`, which
   could not find ANY valid radius, not even a very small one). Reason: the
   first fillet had already replaced the sharp edge with a tangent blend
   surface, so there was no sharp edge left at the union line to fillet a
   second time. The real "fillet a JOIN between two solids" demonstration
   requires leaving the mating edge SHARP until after the boolean union,
   then filleting it once.
"""
import json
import time
import struct
from pathlib import Path

from build123d import *

OUT = Path(__file__).resolve().parent.parent / "out" / "cad_part"
OUT.mkdir(parents=True, exist_ok=True)

timings = {}
errors = []


def tic():
    return time.perf_counter()


def tock(t0):
    return time.perf_counter() - t0


FORGED = 1.2    # named radius, "forged edge" (C1 naming convention)
MACHINED = 0.6  # "machined edge"
STAMPED = 0.3   # "stamped edge" -- 1.2 : 0.3 = 4:1 ratio, 3 distinct radii


def edges_at_z(edge_list, z, tol=0.05):
    """Robust edge-at-height selector: filter by the Z of the edge's own
    bounding box (both min and max must sit at z) rather than build123d's
    Plane-based filter_by, which gave empty/wrong selections for this
    loft/cut topology (see note 3 above)."""
    out = []
    for e in edge_list:
        bb = e.bounding_box()
        if abs(bb.min.Z - z) < tol and abs(bb.max.Z - z) < tol:
            out.append(e)
    return ShapeList(out)


# ---------------------------------------------------------------------------
# Part A: grip body, a LOFT between three profiles of different size/shape
# along its length -- a real swept/lofted body, which neither forma nor the
# Rust kit's primitive stack can express directly (confirmed in forma_test.py).
# Only the TOP cap is filleted here (radius = FORGED). The BOTTOM cap is left
# sharp on purpose: it becomes the join edge with the receiver below, and
# gets its own fillet only after the union (see note 5 above).
# ---------------------------------------------------------------------------
t0 = tic()
with BuildPart() as grip:
    with BuildSketch(Plane.XY.offset(0)):
        RectangleRounded(34, 20, 4)
    with BuildSketch(Plane.XY.offset(40)):
        RectangleRounded(30, 24, 6)
    with BuildSketch(Plane.XY.offset(85)):
        RectangleRounded(20, 26, 8)
    loft()
    top_edges = edges_at_z(grip.edges(), 85.0)
    print(f"grip top edges: {len(top_edges)}")
    try:
        fillet(top_edges, radius=FORGED)
    except Exception as ex:
        errors.append(f"grip top fillet r={FORGED}: {ex}")

grip_solid = grip.part
timings["grip_loft_and_fillet_s"] = tock(t0)
print(f"grip loft+fillet volume={grip_solid.volume:.2f} mm^3 faces={len(grip_solid.faces())} in {timings['grip_loft_and_fillet_s']:.3f}s")

# ---------------------------------------------------------------------------
# Part B: receiver block with a boolean-cut pocket that gets a CHAMFERED rim.
# ---------------------------------------------------------------------------
t1 = tic()
with BuildPart() as receiver:
    Box(60, 30, 28)
    with BuildSketch(Plane.XY.offset(14)):
        RectangleRounded(36, 18, 2)
    extrude(amount=-8, mode=Mode.SUBTRACT)
    # chamfer the pocket rim: edges lying in the z=14 plane that are NOT the
    # long outer-box top edges (length < 40 excludes the 60mm/30mm box edges)
    pocket_edges = ShapeList(
        e for e in edges_at_z(receiver.edges(), 14.0) if e.length < 40
    )
    print(f"pocket rim edges: {len(pocket_edges)}")
    try:
        chamfer(pocket_edges, length=0.5)
    except Exception as ex:
        errors.append(f"pocket rim chamfer: {ex}")

receiver_solid = receiver.part
timings["receiver_and_pocket_s"] = tock(t1)
print(f"receiver volume={receiver_solid.volume:.2f} mm^3 faces={len(receiver_solid.faces())} in {timings['receiver_and_pocket_s']:.3f}s")

# ---------------------------------------------------------------------------
# JOIN: union grip onto receiver, then fillet the seam edges at MACHINED
# radius -- the operation TOOLS.md says forma's per-edge-class bevel and the
# Rust kit's primitives cannot do (a smooth blend between two *separately
# authored* solids at their boolean seam, not a bevel on one solid's edge).
# ---------------------------------------------------------------------------
t2 = tic()
grip_positioned = Pos(0, 0, 28) * grip_solid
with BuildPart() as assembly:
    add(receiver_solid)
    add(grip_positioned)
    seam_edges = edges_at_z(assembly.edges(), 28.0)
    # exclude the receiver's own long outer-box top edges (60/30mm); keep
    # only the short edges of the grip footprint sitting on the shelf
    seam_edges = ShapeList(e for e in seam_edges if e.length < 30)
    print(f"seam candidate edges: {len(seam_edges)}")
    try:
        fillet(seam_edges, radius=MACHINED)
    except Exception as ex:
        errors.append(f"JOIN fillet at seam r={MACHINED}: {ex}")

assembly_solid = assembly.part
timings["union_and_join_fillet_s"] = tock(t2)
print(f"assembly volume={assembly_solid.volume:.2f} mm^3 faces={len(assembly_solid.faces())} in {timings['union_and_join_fillet_s']:.3f}s")

# ---------------------------------------------------------------------------
# Fastener holes: 4-hole linear/rectangular pattern through the receiver base,
# plus a 6-hole polar pattern around the top of the grip (tertiary detail),
# the polar holes' top rims filleted at STAMPED radius (the third, smallest
# of the three distinct fillet radii -- 1.2 : 0.3 = 4:1 span, as required).
# ---------------------------------------------------------------------------
t3 = tic()
with BuildPart() as final:
    add(assembly_solid)
    with BuildSketch(Plane.XY.offset(0)):
        with Locations((-20, -10), (20, -10), (-20, 10), (20, 10)):
            Circle(1.5)
    extrude(amount=29, mode=Mode.SUBTRACT)

    # grip top is at global z = 28 (union offset) + 85 (loft height) = 113.
    # An earlier version of this script used z=125 here, which is above the
    # part's actual bounding box (max Z = 113): the subtract cut nothing,
    # silently (same class of footgun as note 4), and the later fillet call
    # on an empty edge list failed with a confusing "radius 0.3" error
    # instead of a clear "no edges selected" message.
    GRIP_TOP_Z = 113.0
    with Locations((0, 0, GRIP_TOP_Z - 2)):
        with PolarLocations(radius=8, count=6):
            Cylinder(radius=0.8, height=4, mode=Mode.SUBTRACT)

    hole_rim_edges = ShapeList(
        e for e in edges_at_z(final.edges(), GRIP_TOP_Z) if 2.5 < e.length < 6.0
    )
    print(f"polar hole rim edges: {len(hole_rim_edges)}")
    try:
        fillet(hole_rim_edges, radius=STAMPED)
    except Exception as ex:
        errors.append(f"polar hole rim fillet r={STAMPED}: {ex}")

final_solid = final.part
timings["fastener_holes_s"] = tock(t3)
print(f"final volume={final_solid.volume:.2f} mm^3 faces={len(final_solid.faces())} edges={len(final_solid.edges())}")

# ---------------------------------------------------------------------------
# Exports
# ---------------------------------------------------------------------------
t4 = tic()
export_step(final_solid, str(OUT / "test_part.step"))
timings["export_step_s"] = tock(t4)
timings["export_step_bytes"] = (OUT / "test_part.step").stat().st_size

for tol_name, tol in [("coarse", 0.3), ("fine", 0.02)]:
    t5 = tic()
    export_stl(final_solid, str(OUT / f"test_part_{tol_name}.stl"), tolerance=tol, angular_tolerance=0.3)
    dt = tock(t5)
    with open(OUT / f"test_part_{tol_name}.stl", "rb") as f:
        data = f.read()
    ntri = struct.unpack("<I", data[80:84])[0] if len(data) > 84 else None
    timings[f"export_stl_{tol_name}_s"] = dt
    timings[f"export_stl_{tol_name}_triangles"] = ntri
    print(f"STL {tol_name} tol={tol}: {ntri} triangles in {dt:.3f}s")

glb_t = tic()
try:
    export_gltf(final_solid, str(OUT / "test_part.glb"), binary=True)
    timings["export_glb_s"] = tock(glb_t)
except Exception as ex:
    errors.append(f"glb export: {ex}")
    timings["export_glb_s"] = None

bb = final_solid.bounding_box()
timings["bbox_min"] = [bb.min.X, bb.min.Y, bb.min.Z]
timings["bbox_max"] = [bb.max.X, bb.max.Y, bb.max.Z]
timings["volume_mm3"] = final_solid.volume
timings["surface_area_mm2"] = final_solid.area
timings["n_faces"] = len(final_solid.faces())
timings["n_edges"] = len(final_solid.edges())
timings["errors"] = errors
timings["radii_used_mm"] = {"forged": FORGED, "machined": MACHINED, "stamped": STAMPED}
timings["radius_ratio"] = FORGED / STAMPED

with open(OUT / "timings.json", "w") as f:
    json.dump(timings, f, indent=2)

print(json.dumps(timings, indent=2))
print(f"ERRORS: {len(errors)}")
for e in errors:
    print(" -", e)
print("DONE")
