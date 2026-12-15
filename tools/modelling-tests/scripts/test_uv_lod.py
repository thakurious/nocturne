"""
Tier-1 item 4: xatlas (UV unwrap) and meshoptimizer (LOD simplification)
Python wheels on Python 3.14, as alternatives to Blender's own tools.

Run with: venv/bin/python -I scripts/test_uv_lod.py
"""
import json
import time
from pathlib import Path

import numpy as np
import trimesh
import xatlas
import meshoptimizer

WORK = Path(__file__).resolve().parent.parent
CAD = WORK / "out" / "cad_part"
OUT = WORK / "out" / "uv_lod"
OUT.mkdir(parents=True, exist_ok=True)

results = {}


def tic():
    return time.perf_counter()


def tock(t0):
    return time.perf_counter() - t0


mesh = trimesh.load(CAD / "test_part_fine.stl")
print(f"loaded fine mesh: {len(mesh.faces)} faces, {len(mesh.vertices)} verts")

# --- xatlas unwrap ---
t0 = tic()
vmapping, indices, uvs = xatlas.parametrize(mesh.vertices, mesh.faces)
dt = tock(t0)
results["xatlas"] = {
    "status": "WORKS",
    "time_s": dt,
    "input_tris": len(mesh.faces),
    "output_tris": len(indices),
    "uv_count": len(uvs),
    "uv_min": uvs.min(axis=0).tolist(),
    "uv_max": uvs.max(axis=0).tolist(),
}
print(f"xatlas: {dt:.3f}s, {len(indices)} tris unwrapped, uv range {uvs.min():.4f}..{uvs.max():.4f}")

# --- meshoptimizer simplification from the coarse base, LOD1 (~30%) and LOD2 (~10%) ---
coarse = trimesh.load(CAD / "test_part_coarse.stl")
verts = np.ascontiguousarray(coarse.vertices, dtype=np.float32)
idx = np.ascontiguousarray(coarse.faces, dtype=np.uint32).flatten()
base_tri_count = len(coarse.faces)
print(f"coarse base: {base_tri_count} tris")

meshopt_results = {}
for ratio, name in [(0.30, "LOD1_30pct"), (0.10, "LOD2_10pct")]:
    target_index_count = int(len(idx) * ratio)
    dest = np.zeros_like(idx)
    result_error = np.zeros(1, dtype=np.float32)
    t0 = tic()
    n_indices = meshoptimizer.simplify(
        dest, idx, verts,
        target_index_count=target_index_count,
        target_error=1.0,  # allow large error so it actually reaches the target ratio
        result_error=result_error,
    )
    dt = tock(t0)
    out_tris = n_indices // 3
    meshopt_results[name] = {
        "time_s": dt,
        "target_tris": target_index_count // 3,
        "output_tris": out_tris,
        "result_error": float(result_error[0]),
    }
    print(f"meshoptimizer {name}: target={target_index_count//3} tris, got {out_tris} tris, error={result_error[0]:.5f}, in {dt:.3f}s")

results["meshoptimizer"] = {"status": "WORKS", "base_tris": base_tri_count, "lods": meshopt_results}

with open(OUT / "uv_lod_results.json", "w") as f:
    json.dump(results, f, indent=2)
print(json.dumps(results, indent=2))
print("DONE test_uv_lod")
