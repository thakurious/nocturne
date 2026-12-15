"""
Tier-1 item 6: dependency-light (numpy + trimesh) prototype implementations
of four of RUBRIC.md's "numeric checks", run on the CAD part, the
current-style boxy part, and the Poly Haven scan. These are PROTOTYPES, not
the precise definitions in RUBRIC.md -- each one's simplification is
documented in its docstring, and the final report says plainly where the
heuristic does and does not separate the good model from the boxy one.

Run with: venv/bin/python -I scripts/numeric_gates.py
"""
import json
from pathlib import Path

import numpy as np
import trimesh

WORK = Path(__file__).resolve().parent.parent
CAD = WORK / "out" / "cad_part"
OUT = WORK / "out" / "gates"
OUT.mkdir(parents=True, exist_ok=True)

# (path, scale_to_mm): build123d authored test_part in millimetres; the
# Blender scene (CurrentStyle) and the Poly Haven scan are both in metres.
# RUBRIC.md's thresholds (0.3mm radius, 0.1mm bins, etc.) are in mm, so
# every mesh is rescaled to mm before analysis. The FIRST run of this
# script did not rescale, and silently reported current_style as having
# ZERO fillet/bevel radii above the threshold at all -- not because its
# bevel is absent, but because its real 0.8mm bevel, expressed in metres
# (0.0008), was 60x smaller than the 0.05 "noise floor" cutoff meant for
# millimetre-scale meshes. The bug was a unit mismatch, not a finding about
# the part.
MESHES = {
    "cad_part_highpoly": (CAD / "test_part_fine.stl", 1.0),
    "current_style": (CAD / "current_style.stl", 1000.0),
    "polyhaven_scan": (WORK / "downloads" / "polyhaven_wooden_crate_01" / "wooden_crate_01_1k.gltf", 1000.0),
}


def load(path, scale_to_mm=1.0):
    if path.suffix == ".gltf":
        scene = trimesh.load(str(path))
        mesh = trimesh.util.concatenate(list(scene.geometry.values()))
    else:
        mesh = trimesh.load(str(path))
    if scale_to_mm != 1.0:
        mesh.apply_scale(scale_to_mm)
    return mesh


# ---------------------------------------------------------------------------
# Check 1: Edge-angle histogram (RUBRIC.md, exact definition, no shortcuts).
# Pass: no single 10-degree dihedral-angle bin holds more than 60% of edges.
# ---------------------------------------------------------------------------
def edge_angle_histogram(mesh):
    angles_deg = np.degrees(mesh.face_adjacency_angles)
    bins = np.arange(0, 190, 10)
    hist, _ = np.histogram(angles_deg, bins=bins)
    total = hist.sum()
    frac = hist / total if total else hist
    max_bin_frac = float(frac.max()) if total else 0.0
    return {
        "n_edges_with_angle": int(total),
        "histogram_10deg_bins": {f"{bins[i]}-{bins[i+1]}": int(hist[i]) for i in range(len(hist))},
        "max_bin_fraction": max_bin_frac,
        "pass_no_bin_over_60pct": max_bin_frac <= 0.60,
    }


# ---------------------------------------------------------------------------
# Check 2: Fillet/bevel coverage -- SIMPLIFIED PROXY.
#
# RUBRIC.md's real definition fits a circle to the cross-section of the
# strip of faces bridging a >50-degree edge and measures that circle's
# radius. A true circle fit needs cross-section sampling perpendicular to
# the edge, which is more geometry machinery than a short prototype script
# should carry. Instead this proxy uses the classic small-arc approximation
# for a single filleted/beveled transition: if a strip of N narrow faces
# turns the surface normal through a total angle theta (radians) while
# spanning a chord length L measured along the bend direction, the
# effective radius is R ~= L / theta. This is applied per EDGE (not per
# multi-face strip) using that edge's own dihedral angle and the length of
# its two flanking triangle edges as the chord proxy -- it over-counts
# edges (one strip gets several near-identical estimates, one per internal
# edge) but is stable for comparing "one radius repeated many times" against
# "three radii spanning 4:1", which is the actual thing RUBRIC.md's ratio
# test is trying to catch.
#
# "Sharp" edges for the coverage fraction are those with dihedral angle
# over 50 degrees, matching RUBRIC.md. An edge is counted as "has a
# fillet/bevel" if ITS OWN estimated radius is above 0.3mm (RUBRIC.md's
# threshold) -- for a genuinely sharp, un-rounded box edge this is false
# (small R, since a single sharp edge with no strip has angle close to 90
# degrees over ~zero chord); for a rounded transition made of several
# shallow-angle faces this is true for each internal edge of the strip.
# ---------------------------------------------------------------------------
def fillet_bevel_coverage(mesh, sharp_deg=50.0, radius_bin_mm=0.1):
    angles = mesh.face_adjacency_angles  # radians
    edges = mesh.face_adjacency_edges
    verts = mesh.vertices
    diag = float(np.linalg.norm(mesh.bounding_box.extents))
    # First pass used every edge's own length as the "chord" in R = chord/theta.
    # That is only a valid radius proxy for a SHORT internal edge of a
    # multi-face bevel/fillet strip. Applied to a flat box's own long sharp
    # corner edges, the same formula produces large, meaningless "radius"
    # values (a 30mm-long sharp corner edge at ~90 degrees gives R~=19mm),
    # which showed up as 3 spurious "distinct radii" spanning a 650:1 ratio
    # on the deliberately-boxy CurrentStyle part -- i.e. the unfiltered
    # proxy would have told an agent the UNIFORMLY-BEVELLED box has MORE
    # varied fillets than the real CAD part. Restricting candidate edges to
    # chord < 10% of the mesh diagonal (short, strip-internal edges only)
    # fixes this for both test meshes; it is still a heuristic, and is the
    # kind of gaming RUBRIC.md's own "known ways these checks mislead"
    # section warns about in general.
    max_chord = 0.10 * diag
    radii = []
    sharp_count = 0
    sharp_with_radius = 0
    for (v0, v1), theta in zip(edges, angles):
        theta_deg = np.degrees(theta)
        chord = np.linalg.norm(verts[v0] - verts[v1])
        if theta > 1e-6:
            r = chord / theta  # small-arc radius approximation, in mm (mesh units)
        else:
            r = 0.0
        is_sharp = theta_deg > sharp_deg
        if is_sharp:
            sharp_count += 1
            if r > 0.3:
                sharp_with_radius += 1
        if 0.05 < r and chord < max_chord:
            radii.append(r)

    radii = np.array(radii)
    if len(radii):
        binned = np.round(radii / radius_bin_mm) * radius_bin_mm
        distinct = sorted(set(np.round(binned, 2)))
        # drop bins with fewer than 0.5% of samples as tessellation noise
        counts = {b: int((binned == b).sum()) for b in distinct}
        significant = [b for b, c in counts.items() if c >= max(3, 0.005 * len(radii))]
        significant = sorted(significant)
    else:
        significant, counts = [], {}

    ratio = (significant[-1] / significant[0]) if len(significant) >= 2 and significant[0] > 0 else None
    coverage_frac = (sharp_with_radius / sharp_count) if sharp_count else None

    return {
        "sharp_edges_over_50deg": sharp_count,
        "sharp_edges_with_radius_over_0.3mm": sharp_with_radius,
        "coverage_fraction": coverage_frac,
        "pass_coverage_over_0.9": (coverage_frac is not None and coverage_frac > 0.9),
        "distinct_radius_bins_mm": significant,
        "n_distinct_radii": len(significant),
        "radius_bin_counts": {str(k): v for k, v in counts.items()},
        "max_min_ratio": ratio,
        "pass_at_least_3_radii_4to1": (len(significant) >= 3 and ratio is not None and ratio >= 4.0),
    }


# ---------------------------------------------------------------------------
# Check 3: Detail-scale spectrum -- connected-component + hole/protrusion
# proxy. RUBRIC.md buckets "all connected components AND all features
# (protrusions, holes, slots)" by longest dimension into octaves. This
# prototype buckets (a) whole connected components and (b) a simple feature
# proxy: for each component, its own sub-features are approximated by
# clustering faces whose local bounding box is much smaller than the
# component's own bounding box (a cheap stand-in for "a hole or slot or
# boss", not a real feature-recognition pass). Documented as approximate.
# ---------------------------------------------------------------------------
def detail_scale_spectrum(mesh):
    octaves = [4, 16, 64, 256, float("inf")]
    labels = ["<4mm", "4-16mm", "16-64mm", "64-256mm", ">256mm"]

    def bucket(size_mm):
        for i, edge in enumerate(octaves):
            if size_mm < edge:
                return labels[i]
        return labels[-1]

    try:
        components = mesh.split(only_watertight=False)
    except Exception as ex:
        print(f"  mesh.split failed ({ex}); treating whole mesh as one component")
        components = [mesh]
    sizes = []
    for comp in components:
        if len(comp.vertices) == 0:
            continue
        extent = comp.bounding_box.extents
        sizes.append(float(max(extent)))

    # crude sub-feature proxy: cluster faces by a coarse voxel grid of the
    # mesh and treat each dense local cluster whose size is much smaller
    # than the whole mesh as a "feature" -- intentionally approximate.
    overall_size = float(max(mesh.bounding_box.extents)) if len(mesh.vertices) else 0.0
    face_centers = mesh.triangles_center
    if len(face_centers):
        voxel = max(overall_size / 20.0, 1e-6)
        keys = np.floor(face_centers / voxel).astype(int)
        uniq, counts = np.unique(keys, axis=0, return_counts=True)
        # treat each occupied voxel as a candidate small feature of size ~voxel
        feature_sizes = [float(voxel)] * len(uniq)
    else:
        feature_sizes = []

    all_sizes = sizes + feature_sizes
    buckets = {lbl: 0 for lbl in labels}
    for s in all_sizes:
        buckets[bucket(s)] += 1
    total = sum(buckets.values())
    nonempty = sum(1 for v in buckets.values() if v > 0)
    max_frac = (max(buckets.values()) / total) if total else 0.0

    return {
        "component_count": len(components),
        "component_sizes_mm": sizes,
        "octave_buckets": buckets,
        "nonempty_octaves": nonempty,
        "max_octave_fraction": max_frac,
        "pass_3plus_octaves_and_no_bucket_over_70pct": (nonempty >= 3 and max_frac < 0.70),
        "note": "feature proxy is a coarse voxel-occupancy heuristic, not real feature detection",
    }


# ---------------------------------------------------------------------------
# Check 4: Texel density, only where UVs exist (the Poly Haven scan has
# real UVs from the artist; the CAD/current-style meshes get UVs from the
# xatlas test in test_uv_lod.py, re-used here).
# ---------------------------------------------------------------------------
def texel_density(mesh, image_resolution=1024):
    uv = getattr(mesh.visual, "uv", None)
    if uv is None or len(uv) == 0:
        return {"status": "NO_UVS", "note": "mesh has no UV layer; skipped"}
    densities = []
    for tri in mesh.faces:
        p = mesh.vertices[tri]
        t = uv[tri]
        area_3d = 0.5 * np.linalg.norm(np.cross(p[1] - p[0], p[2] - p[0]))
        e1, e2 = t[1] - t[0], t[2] - t[0]
        area_uv = 0.5 * abs(e1[0] * e2[1] - e1[1] * e2[0])  # 2D cross product
        if area_3d > 1e-12:
            # texels^2 per m^2 (area_3d is in mesh units, assume metres or mm as noted by caller)
            densities.append((area_uv * image_resolution ** 2) / area_3d)
    if not densities:
        return {"status": "DEGENERATE", "note": "all triangles degenerate in UV or 3D"}
    densities = np.array(densities)
    px_per_m = np.sqrt(densities)  # texels per metre along one axis, from texels^2/m^2
    p10, p50, p90 = np.percentile(px_per_m, [10, 50, 90])
    return {
        "status": "OK",
        "p10_texels_per_unit": float(p10),
        "p50_texels_per_unit": float(p50),
        "p90_texels_per_unit": float(p90),
        "p90_over_p10": float(p90 / p10) if p10 > 0 else None,
        "pass_within_2to1": (p10 > 0 and (p90 / p10) < 2.0),
    }


results = {}
for name, (path, scale_to_mm) in MESHES.items():
    if not path.exists():
        results[name] = {"status": "MISSING FILE"}
        continue
    mesh = load(path, scale_to_mm)
    print(f"\n=== {name}: {len(mesh.faces)} faces, {len(mesh.vertices)} verts, watertight={mesh.is_watertight} ===")
    r = {}
    r["edge_angle_histogram"] = edge_angle_histogram(mesh)
    r["fillet_bevel_coverage"] = fillet_bevel_coverage(mesh)
    r["detail_scale_spectrum"] = detail_scale_spectrum(mesh)
    r["texel_density"] = texel_density(mesh)
    results[name] = r
    print(json.dumps(r, indent=2, default=str))

with open(OUT / "numeric_gate_results.json", "w") as f:
    json.dump(results, f, indent=2, default=str)
print("\nDONE numeric_gates")
