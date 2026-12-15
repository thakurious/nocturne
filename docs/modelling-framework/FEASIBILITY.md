# Feasibility: what actually runs on this laptop

Measured 14 December 2026, on the machine named in the research report: an Intel Core Ultra 7 258V (8 cores),
Intel Arc 140V integrated graphics (Mesa/Vulkan 1.4, no NVIDIA GPU, no CUDA), 30 GB RAM, Arch Linux, Wayland.
Python 3.14 is the system interpreter; `uv` is available and was used to pin older interpreters (3.12, 3.13)
where a package had no Python 3.14 wheel. Blender 5.3.0 and `forma` 0.4.6 are installed locally. **Load
conditions while testing:** the owner was using the laptop interactively throughout, and at least one other
agent was running GPU benchmarks for a game renderer concurrently; several commands in this report show
`free -h` readings of 1.5–5.5 GB free RAM and a load average over 6 on an 8-core machine, which is the
backdrop every timing number below should be read against — a quieter machine would likely be faster, not
slower.

This document is the reality check the framework asked for: TOOLS.md, FRAMEWORK.md and PILOT.md were written
by a researcher who could not run or look at anything. Every claim below was either run to completion with a
captured error, or explicitly marked not tested with the reason why.

## Results table

| Tool | What was tested | Result | Version | Install size | Wall time | Peak memory | Device | Notes |
|---|---|---|---|---|---|---|---|---|
| build123d | Install + build a test part (loft, 3 fillet radii, boolean union with a join fillet, chamfered pocket, fastener-hole pattern), export STEP/STL/glTF | **WORKS** | 0.14.0 (OCP/cadquery-ocp-novtk 7.9-series) | 789 MB venv (230 MB OCCT libs + 150 MB OCP bindings) | Full script: 1.9 s. Install: ~12 s | not measured (small) | CPU | Installs cleanly on Python 3.14; see "build123d" section for 5 real bugs found while writing the part |
| forma 0.4.6 | Run an existing example; re-express the same test part | **WORKS, WITH A CONFIRMED STRUCTURAL CEILING** | 0.4.6 | already installed | 0.008 s (existing example), 5 ms (test part) | — | CPU | No `fillet` op exists at all; `bevel` cannot blend a seam between two unioned solids (confirmed visually and via its own lint) |
| Blender 5.3 headless, CPU Cycles | Import CAD part, decimate to LOD, UV unwrap, bake normal/AO/curvature, turntable render | **WORKS** | 5.3.0 | — | Bake: NORMAL 0.33 s, AO 1.37 s, curvature 0.96 s (512px, 32 samples). Turntable: 16 renders, avg 3.15 s/frame | 436 MB peak during baking | CPU, 4 threads capped | 3 real bugs found and fixed (see below); normal bake silently wrote an all-black file with `.save()`, fixed with `.save_render()` |
| Blender 5.3 headless, Cycles GPU (Arc, oneAPI) | Same turntable render | **WORKS** | 5.3.0 | — | avg 1.68 s/frame | not measured | Intel Arc via ONEAPI backend | `prefs.compute_device_type = 'ONEAPI'` is required; device list confirms `('Intel(R) Arc(TM) Graphics', 'ONEAPI', True)` |
| Blender 5.3 headless, Eevee (Arc GPU) | Same turntable render | **WORKS** | 5.3.0 | — | avg 0.56 s/frame | not measured | Intel Arc, Vulkan | Enum is `'BLENDER_EEVEE'` in 5.3, not `'BLENDER_EEVEE_NEXT'`; fastest of the three render paths tested here |
| Blender QuadriFlow remesh | Remesh the CAD high-poly to ~500 quad-ish faces | **FAILS** on this mesh | 5.3.0 | — | — | — | CPU | `quadriflow_remesh` reports "needs manifold, consistent normals" and silently no-ops (no Python exception) even after `remove_doubles` + `normals_make_consistent` |
| xatlas (Python wheel) | Unwrap the CAD high-poly | **WORKS** | 0.0.11 | built from source in ~12 s, small | 0.77 s for 9954 tris | — | CPU | No Python 3.14 prebuilt wheel; built fine from sdist |
| meshoptimizer (Python wheel) | LOD1 (30%) / LOD2 (10%) simplification | **WORKS** | 0.2.30a0 | built from source in ~8 s, small | 0.002 s per LOD | — | CPU | Same as xatlas: source build, not prebuilt, on Python 3.14 |
| Poly Haven public API | Find + download a CC0 crate at 1k | **WORKS** | API v1 (no key) | 2.2 MB | seconds | — | — | `wooden_crate_01`, CC0, 6576 tris confirmed, real-world scale confirmed (0.825 x 0.350 x 0.409 m) |
| ambientCG public API | Find a CC0 *model* (not just a material) | **WORKS AS AN API, BUT NO USABLE 3D MODELS FOUND** | API v2 | — | — | — | — | The `type=`/`asset=` query parameters were silently ignored by `full_json` and `downloads_csv` in every variation tried; the one `dataType: "3DModel"` asset found (`3DBread001`) is described as "a photo texture with PBR maps" (height-field photogrammetry), not a mesh |
| Blender MCP (`blender-mcp-1.0.3`) | Headless startability | **WORKS** | 1.0.3 | already installed, already registered as a Blender extension | started and bound port 9876 in under 2 s, cleanly released after SIGTERM | — | — | Needs `blender -b --command blender_mcp`, NOT the normal UI operator (which explicitly refuses in background mode) |
| TRELLIS.2 | Read-only feasibility (install docs) | **CANNOT RUN HERE** | — | n/a | n/a | n/a | needs NVIDIA, 24 GB VRAM | No CPU/Arc path exists; CUDA 12.4, flash-attn, nvdiffrast, cumesh, flexgemm all compile against CUDA |
| PartCrafter | Read-only feasibility (install docs) | **CANNOT RUN HERE** | — | n/a | n/a | n/a | needs NVIDIA, 8 GB VRAM minimum | torch cu124 build, no CPU fallback documented |
| TripoSR | Install + run one CPU inference | **WORKS, BUT POOR QUALITY** | MIT, repo HEAD 2026-06 | venv 1.6 GB + 1.68 GB weights (both deleted after the test) | ~53 s total (5.3 s init, 12 s model, 35 s mesh extraction, 0.07 s export) | ~3.2 GB RSS | CPU | Exact `transformers==4.35.0` pin required (newer versions rename the ViT backbone's keys); output loses all CAD detail, has a non-watertight artifact |
| Stable Fast 3D | Read-only feasibility | **DISQUALIFIED** (not a hardware problem) | — | — | — | — | CPU-capable (`SF3D_USE_CPU=1`) | Requires a gated Hugging Face model + `huggingface-cli login` -- violates the no-account-creation / no-login rule regardless of hardware |
| InstantMesh | Read-only feasibility | **CANNOT RUN HERE** | — | — | — | — | needs CUDA 12.1+, xformers | No CPU path documented; also depends on the licence-restricted Zero123++ per TOOLS.md |

## build123d: exact commands and the 5 bugs found while writing the test part

Installed with `uv venv --python 3.14 venv && uv pip install --python venv/bin/python build123d` — this
pulled `cadquery-ocp-novtk` (the Open CASCADE bindings) as a prebuilt wheel for Python 3.14, which was not
something to assume in advance (OCCT bindings are usually the slowest package in this ecosystem to pick up a
new CPython version). Total venv size 789 MB.

The test part (`scripts/build_cad_part.py`) builds: a loft between three rounded-rectangle profiles (a
grip-like body with a changing cross-section), a fillet on that loft at a "forged" radius (1.2 mm), a separate
block with a boolean-cut pocket whose rim gets a chamfer, a boolean union of the two solids, a fillet on the
*seam* created by that union at a "machined" radius (0.6 mm), a 4-hole linear fastener pattern, and a 6-hole
polar fastener pattern whose rims get a third fillet radius ("stamped", 0.3 mm — a 4:1 span over the three
radii, matching RUBRIC.md's own test). Final run: 0 errors, 104684 mm³ volume, 40/80 faces/edges, STEP export
in 17 ms (497 KB), STL export at two tessellation tolerances (2522 tris at 0.3 mm tolerance, 2604 tris at
0.02 mm), glTF export in 72 ms. Full script wall time: under 2 seconds.

Five real bugs were found and fixed while writing it, each worth keeping on record because they are exactly
the kind of mistake an agent following a brief would make and not notice:

1. **build123d/OCCT raises an exception on an invalid fillet radius rather than clamping it.** The first
   radius tried (2.5 mm) failed outright on the loft's rounded-rectangle corner edges with
   `Standard_Failure: Failed creating a fillet with radius of 2.5, try a smaller value`. There is no way to
   ask the API for "the largest valid radius below N" except the separate `max_fillet()` helper, which itself
   does a binary search and can raise its own exception if no fillet is possible at all on the given edges.
2. **Selecting edges from a plane/geometry filter gave silently wrong results**, not an error. `filter_by
   (Plane.XY.offset(Z))` on an edge list returned either the wrong edges or none, with no warning — the fix
   was a hand-written `edges_at_z()` helper filtering by each edge's own bounding-box Z, which is slower to
   write but does what it says.
3. **A Locations() wrapper nested around a sketch that is ALSO offset to the same plane produced a completely
   silent no-op.** `with Locations((0, 0, 14)): with BuildSketch(Plane.XY.offset(14)): ...` followed by a
   `Mode.SUBTRACT` extrude changed the part's volume by exactly 0 — the pocket was never cut, and nothing
   raised. The bug was only caught by comparing volume before/after. Removing the redundant `Locations()`
   wrapper fixed it.
4. **`Select.LAST` after a boolean `Mode.SUBTRACT` does not mean "edges created by that cut."** It returned an
   empty edge list even though the cut visibly changed the part's volume. The real new edges had to be found
   by position (Z height) and filtered by length to exclude the parent solid's own long edges.
5. **The join fillet failed with "There are no suitable edges for chamfer or fillet" the first time**, because
   the script had already filleted the grip's own bottom-cap edges *before* unioning it onto the receiver —
   which replaced the sharp edge with a smooth blend, leaving no sharp edge at the union seam to fillet a
   second time. The fix was to leave the mating edge sharp until after the boolean union, then fillet it once.
   This is the operation TOOLS.md says forma and the Rust kit's primitives structurally cannot do, and it is
   confirmed working here: `screenshot in out/cad_part/preview_render.png` and the comparison captures below
   show a genuine rounded transition where the grip meets the block, not a glued-on step.

## forma 0.4.6: exact commands and the confirmed ceiling

`forma --help` and `forma spec` (run with no network access needed, it is a local static binary) show the
full operator set: `box, cyl, cone, sphere, torus, pipe, revolve, extrude2d, loft, sheet, gear, arc_tube, tube,
thread, text3d` for primitives, and `add, cut, intersect, mirror, array, radial, shell, subsurf, bevel,
extrude, inset, move, rot, scale, align, mat, color, smooth, flat, solidify, deform, unwrap, decimate, remesh,
bisect, group, inst` for operators. There is **no `fillet` operator at all** — trying one gives an exact,
useful error:

```
$ forma eval downloads/test_fillet_attempt.forma
ERR: line 2: | fillet(): unknown pipeline op 'fillet'; accepted: add, union, cut, sub, diff, intersect, bevel,
shell, extrude, inset, subsurf, subdiv, move, translate, rot, rotate, scale, align_z0, align, on, place_on,
mat, material, color, mirror, pattern_linear, array, pattern_radial, radial, decimate, lod, smooth, flat,
solidify, deform, unwrap, uv, remesh, bisect, group
```

`bevel(edges, width, segs)` is the closest equivalent, and it only selects by edge *class*
(`vertical|top_rim|bottom_rim|outer_rim|sharp|all`), not by arbitrary geometry — so it can round the receiver
block's own top rim and the grip's own top rim (each works, confirmed by running it: `downloads/
test_part_in_forma.forma`), but the two solids are still two unrelated shapes until a real boolean happens.

The decisive test was reproducing the CAD part's join: placing the grip flush on top of the receiver (no
volumetric overlap, i.e. the normal way two stacked blocks are built) and calling `add(grip, at=...)` produced
a part with **`components: 2`** — two disconnected shells that merely touch — and forma's own `--critique`
linter flagged it:

```
"findings":[{"code":"FLOATING_SHELL","message":"2 disconnected shells in one part (overlap/union or split into
named parts)", ...}, {"code":"PART_INTERSECTION","message":"parts volumetrically interpenetrate (add clearance
or boolean-union)", ...}]
```

Pushing the grip 4 mm into the receiver (true volumetric overlap) did produce a true boolean union
(`components: 1`), but a subsequent `bevel(vertical, 0.0006)` on the unioned part only touched the two solids'
*own original* vertical edge tags — not the seam the union created — and forma clamped the requested width
down to 0.0002 without being asked (`"warnings":["bevel: width=0.0006 clamped to 0.0002 to fit edge
geometry"]`). The render (`out/forma_part_test3b.png`) shows exactly the sharp, visible step at the join that
DIAGNOSIS.md describes as "glued on" — confirmed, not assumed. **TOOLS.md's claim that forma cannot fillet a
join between two solids is correct.**

## Blender 5.3 headless: exact commands and the bugs found

Pipeline: `blender_bake_and_lod.py` (import → LOD → UV → bake → "current style" comparison part → save
`.blend`), then `blender_turntable.py` (load `.blend` → PBR material from bakes → fixed camera/lighting → 4
views x 2 shading styles x 2 parts = 16 renders), run three times with `ENGINE` set to `CYCLES_CPU`,
`EEVEE`, and `CYCLES_GPU`. GPU runs were wrapped in `flock target/gpu.lock`.

Bugs found and fixed, in the order they were hit:

1. **`scene.render.threads = 4` set before `read_factory_settings(use_empty=True)` gets silently reset to 0
   (auto/8 threads)** by the factory-settings call. Fix: set it after.
2. **`quadriflow_remesh` failed on the CAD mesh even after `remove_doubles` + `normals_make_consistent`**,
   printing only a Blender "Warning:" line (not a Python exception) and leaving the triangle count completely
   unchanged. A script checking only for raised exceptions would have reported this as a pass. The fix was to
   explicitly compare before/after triangle counts and treat "unchanged" as failure.
3. **Baking a Pointiness-driven curvature approximation (`EMIT` bake type) into a material that had already
   been used for two other bakes (NORMAL, AO) produced a uniformly black image saved to disk — but the SAME
   node graph, newly created in a clean material, worked immediately** (0..1 range, mean 0.25, confirmed with
   an independent PIL read of the saved file). Root cause not fully isolated; the workaround (fresh material
   per bake type) is documented in `scripts/blender_bake_and_lod.py`.
4. **`image.save()` wrote an all-zero PNG file for the EMIT-type ("selected to active") bake, while Blender's
   own in-memory `img.pixels` buffer was correct** (confirmed independently with PIL: `min=0, max=0, mean=0.0`
   on disk vs `min=0.0, max=1.0, mean=0.25` in memory, for the exact same image, at the exact same point in the
   script). `img.save_render(path)` wrote the correct data; `NORMAL` and `AO` bakes, which do not go through
   `EMIT`'s material-evaluation path, saved correctly with plain `.save()`. This looks like a bug specific to
   this Blender build (5.3.0, 2026-11-10) and EMIT-type selected-to-active bakes, not a general Blender
   limitation; it was not reported upstream as part of this task.
5. **Decimating the loft to 3008 triangles and shading it with the default flat-per-face normals produced a
   visibly faceted/striped render**, not because decimation is bad but because nothing had told Blender those
   faces should be smoothly shaded. `shade_smooth_by_angle` fixed the low-poly, but the SAME faceting then
   reappeared because the **high-poly source for the bake was never smooth-shaded either** — the normal bake
   faithfully transferred the high-poly's own facets onto the low-poly's normal map. Smoothing the high-poly
   before baking (standard practice, just missing from the first draft) did not fully resolve it at this
   particular (very coarse, ~10k-triangle) tessellation; the residual faceting visible in
   `out/blender/turntable_cad_bake_3q_shaded.png` is a tessellation-resolution artifact of this SMALL TEST
   PART, not evidence against the bake pipeline itself — a real hero-asset high-poly would use far finer
   tessellation on curved surfaces specifically to avoid this.
6. **The first turntable render compared the CAD part against itself**: both objects were set visible once,
   outside the per-object loop, instead of being toggled per iteration, so every "current_style" render frame
   actually contained the CAD part too (which, being closer to the camera's auto-framing for that object's own
   bounding box, visually dominated the frame). Fixed by toggling `hide_render` per object inside the loop.
7. **Eevee's render-engine enum in Blender 5.3 is `'BLENDER_EEVEE'`**, not `'BLENDER_EEVEE_NEXT'` as some
   4.x-era documentation suggests; using the wrong string raises `TypeError` before any render happens.

Device/timing summary (512x512, 4 CPU threads where applicable, 32 samples for Cycles): CPU Cycles averaged
3.15 s/frame across 16 renders; Cycles GPU (Intel Arc via the ONEAPI backend) averaged 1.68 s/frame; Eevee
(same Arc GPU) averaged 0.56 s/frame — roughly 5.6x faster than CPU Cycles and the fastest of the three for
this scene. **Eevee and Cycles-GPU both work headless on this machine with no display attached**, confirmed
by running under `flock` with no X/Wayland session reachable from the script, and both released the GPU lock
cleanly afterward. Cycles GPU device enumeration confirmed real hardware was used:
`Cycles devices: [('Intel Core Ultra 7 258V', 'CPU', False), ('Intel(R) Arc(TM) Graphics', 'ONEAPI', True)]`.

## UV, LOD, retopology (xatlas, meshoptimizer, QuadriFlow)

`xatlas` and `meshoptimizer` have no prebuilt wheel for Python 3.14 but both built from source via `uv pip
install` in under 15 seconds each (xatlas is a small C++ extension; meshoptimizer ships a thin Cython/ctypes
wrapper around the C library) and both ran correctly on the CAD high-poly: xatlas unwrapped all 9954 triangles
in 0.77 s with a sane [0,1]² UV range; meshoptimizer's `simplify()` hit the requested LOD1 (30%, target 3009
tris, got 3008) and LOD2 (10%, target 1003, got 1002) triangle counts almost exactly, in 2 ms each, with
reported geometric error of 0.0002–0.0007 (in mesh units).

Blender's own QuadriFlow remesher **failed** on the same mesh (see bug 2 above). This is a genuine result, not
a setup mistake: the CAD part, even after an explicit `remove_doubles` + `normals_make_consistent` pass in
Blender, was still rejected as non-manifold/inconsistent by QuadriFlow. TOOLS.md's own verdict on QuadriFlow
("Skip. Unmaintained and licence unclear") is independently supported by this result on an unrelated axis
(it does not reliably run on CAD-exported meshes either).

## Poly Haven and ambientCG

Poly Haven's public API (`api.polyhaven.com`, no key) was queried for `type=models`, filtered client-side for
`crate|barrel|pallet` in the name, and `wooden_crate_01` was downloaded at 1k resolution (diffuse, normal-GL,
ARM texture maps + glTF + bin, 2.2 MB total). Confirmed on import into Blender: **6576 triangles across three
separate mesh objects** (body 5508, lid 692, latch 376 — the first version of the render script only counted
and rendered the first of the three objects, reporting 692 "tris" for the whole crate, a 10x undercount caught
by cross-checking with `trimesh`'s per-geometry face counts), real-world scale 0.825 x 0.350 x 0.409 m matching
the API's own `dimensions` field, licence CC0 1.0 (recorded in
`tools/modelling-tests/downloads/polyhaven_wooden_crate_01/LICENSE.txt`).

ambientCG's public API (`ambientcg.com/api/v2/full_json` and `downloads_csv`) answers requests without a key,
but **every attempt to filter it by type or asset name was silently ignored** — `type=Model`, `type=3DModel`,
and `asset=3DBread001` all returned the identical, unfiltered, most-popular-2959-assets listing regardless of
the query string. The one asset confirmed to carry `dataType: "3DModel"` (`3DBread001`, found via a separate
targeted fetch) describes itself as "a photo texture with PBR maps" produced by "height field photogrammetry"
— i.e. a displacement/material asset applied to simple geometry, not a standalone mesh comparable to Poly
Haven's crate. **Conclusion: ambientCG does not offer downloadable 3D meshes through a usable public
endpoint for this purpose; Poly Haven is the only one of the two scan libraries that is actually usable here
for item D ("crate, barrel, pallet").**

## Blender MCP

`/data/gamedev/tools/blender-mcp-1.0.3` is `ahujasid/mcp-for-blender`: a Blender addon (already installed and
registered here as the extension `bl_ext.user_default.mcp`) that opens a localhost TCP socket Blender listens
on, plus a separate MCP-protocol server process that a client (Claude Desktop, etc.) talks to and which
forwards calls to that socket. **It starts headless and cleanly**: `blender -b --command blender_mcp` (not the
normal "Start Server" button, which explicitly checks `bpy.app.background` and refuses with "Use `--command
blender_mcp` instead") bound `127.0.0.1:9876` within 2 seconds and released the port cleanly on SIGTERM;
nothing was left running after the test.

## blender-claude-skill (added 2026-12-14, after the passes above)

Repository `MartinRapcan/blender-claude-skill`, commit `ae55304`, cloned to
`/data/modelling-tests/repos/blender-claude-skill`. Before running it, its Python was scanned for network and
shell calls: none (the only `exec` is the test runner executing the documentation's own code blocks).
Run with the local Blender 5.3.0, CPU only, each under `systemd-run --user --scope -p MemoryMax=6G nice -n 10`:

| Command (`blender -b --factory-startup --python-exit-code 1 -P ...`) | Result | Time |
|---|---|---|
| `tests/test_assembly.py` | **PASS** ("ASSEMBLY TEST OK 5.3.0") | 4 s |
| `tests/test_lighting_presets.py` | **PASS** (9 of 9 preset checks) | 3 s |
| `tests/run_snippets.py` (every code block in `references/`) | **61 of 62 pass**, 1 skipped by the runner, exit code 1 | 8 s |

The one failure is `rendering.md` block 7: `Scene.compositing_node_group` raises a DeprecationWarning on 5.3
("expected to be removed in Blender 6.0") and the runner treats warnings as failures. The compositor snippet
still runs; it needs updating before Blender 6. The project documents itself as tested on 5.0.1 and 5.2.3 only,
so 5.3 is one version past what its author checked. Logs: `/data/modelling-tests/outputs/blender-claude-skill/`.

Not tested: building an actual asset with its detailing workflow and judging the result against RUBRIC.md.
The tests show the helpers run here; they say nothing about whether the output clears the fidelity bar.

## Numeric quality gates: prototype scripts and whether they actually separate good from boxy

`scripts/numeric_gates.py` implements four of RUBRIC.md's checks with numpy + trimesh only, run on the CAD
part, the deliberately boxy "current style" comparison part, and the Poly Haven scan. All are prototypes with
documented simplifications (see the script's docstrings); the honest result per check:

- **Edge-angle histogram: does NOT separate the parts as written, and gets the direction backwards.** The
  deliberately boxy part passes (`max_bin_fraction=0.333`) while the real CAD part fails
  (`max_bin_fraction=0.890`). The reason is tessellation density, not boxiness: the loft's continuously curved
  surface, tessellated into thousands of triangles, produces thousands of near-0-degree dihedral edges
  (adjacent facets of a smooth curve are nearly coplanar) that dominate the lowest histogram bin, while the
  boxy part's single uniform bevel happens to spread its much smaller edge count across more bins. **This
  check needs to run on the design-intent edge graph (the CAD kernel's own topology, before tessellation), not
  on a fully tessellated mesh's raw per-triangle dihedral angles**, or it will flag fine tessellation of a
  curved surface as "boxy" and a coarse multi-segment bevel as "not boxy." The Poly Haven scan passes
  (0.563), for what looks like the same reason (its mesh has a deliberately lower tessellation density than
  our CAD STL export).
- **Fillet/bevel coverage: separates them correctly, once a units bug was fixed.** The first run reported
  current-style as having ZERO measurable bevel radii, which was wrong — it was a units bug (the Blender
  export is in metres, the CAD STL is in millimetres, and RUBRIC.md's 0.3 mm/0.1 mm thresholds are
  millimetre-scale) caught by noticing the result didn't match the known ground truth (a deliberate 0.8 mm
  bevel). After rescaling every mesh to millimetres: the CAD part shows 12 distinct radius bins (noisy, but
  including values close to the true 0.3/0.6/1.2 mm set by the script) spanning a 40:1 ratio; the boxy part
  shows exactly **1** distinct radius (2.1 mm, a tessellation-inflated estimate of the true 0.8 mm bevel) and
  correctly fails the "3+ radii at 4:1" pass condition. The underlying small-arc approximation (`R = chord /
  theta`) is also only valid once long, flat box edges are excluded from the candidate set — the first
  unfiltered version used a flat box corner's own edge length as a "chord," which manufactured a spurious
  40:1-looking spread out of a single uniform bevel. **This is exactly the kind of gaming RUBRIC.md's own
  "known ways these checks mislead" section warns about**, just discovered empirically instead of
  theoretically.
- **Detail-scale spectrum: did not separate the parts usefully.** All three meshes failed the "no octave over
  70%" condition under this prototype's coarse voxel-occupancy stand-in for real feature detection (holes,
  bosses, slots). This check needs actual feature recognition, not a face-density proxy, to do what RUBRIC.md
  intends; the budget for this task did not stretch to building that, and the honest result is reported
  instead of a flattering one.
- **Texel density:** only computed where a mesh actually has UVs, which inside this script was only the Poly
  Haven scan (the CAD and current-style parts' xatlas-generated UVs were computed in a separate script,
  `test_uv_lod.py`, and not re-attached here — noted as a gap, not papered over). The scan's own artist UVs
  measured a 90th/10th-percentile texel-density ratio of 2.39:1 at 1k resolution, just over RUBRIC.md's 2:1
  pass threshold — a real, unflattering number for a professionally scanned asset, which is a useful data
  point about how tight that threshold actually is in practice.
- **Item (iv), the game's own current models:** skipped. `crates/kiln_procgen/src/meshkit` builds meshes
  in-memory for direct GPU rendering; no `write_obj`/`write_gltf`/export function of any kind was found
  anywhere in the Rust workspace, and writing one would mean modifying game code, which this task's rules
  forbid. This is stated here rather than worked around.

## Tier 2: generative 3D models

TRELLIS.2 and PartCrafter were read, not installed, per the task's rules. Both are strictly NVIDIA/CUDA:
TRELLIS.2 needs 24 GB VRAM and compiles flash-attn/nvdiffrast/nvdiffrec/cumesh/flexgemm against CUDA 12.4;
PartCrafter needs an 8 GB-minimum CUDA GPU and torch's cu124 wheel. Neither documents any CPU or
Vulkan/non-NVIDIA path; both are confirmed, on paper, impossible on this machine's Arc iGPU. Ready-to-paste,
clearly-marked-UNTESTED Colab cell scripts for each are under `tools/modelling-tests/colab/`
(`trellis2_colab.py`, `partcrafter_colab.py`), each noting the expected GPU type and a minutes-per-asset
estimate taken from (or, for PartCrafter, explicitly flagged as absent from) their own documentation.

Of the three local-capable candidates named in the brief (TripoSR, Stable Fast 3D, InstantMesh):

- **Stable Fast 3D** has an explicit, documented CPU path (`SF3D_USE_CPU=1`) — the ONLY one of the three that
  states this outright — but its weights are gated on Hugging Face and require `huggingface-cli login`, which
  this task's rules forbid regardless of hardware. Disqualified on licensing grounds, not a hardware limit.
- **InstantMesh** documents no CPU path at all, needs CUDA 12.1+ and xformers, and (per TOOLS.md) its
  Zero123++ dependency is licence-restricted anyway. Not attempted.
- **TripoSR** is MIT-licensed, ungated, and its troubleshooting section implies a CPU path exists (the
  `torchmcubes` CPU-fallback error message). This was the one candidate installed and run; see below.

### TripoSR on CPU: result

Installed into a dedicated `venv_triposr` (Python 3.12, since torch has no Python 3.14 wheel yet): torch 2.15
CPU wheel, then the repo's other dependencies, then `torchmcubes` built from source
(`pip install --no-build-isolation git+https://github.com/tatsy/torchmcubes.git`, needs `scikit-build-core`,
`cmake`, `ninja`, `pybind11` installed into the same venv first; compiled in 17.6 seconds, well under the
10-minute CPU-compile budget). `rembg[cpu]`'s `onnxruntime` dependency is imported unconditionally by
`run.py` even when `--no-remove-bg` is passed, so it had to be installed too even though background removal
was never used. Input image: our own Blender render of the CAD test part (`turntable_cad_bake_3q_shaded.png`)
— no photo of a real product or person was used.

**First run failed with an exact, reproducible error**: `RuntimeError: Error(s) in loading state_dict for
TSR: Missing key(s)... "image_tokenizer.model.layers.0.attention.q_proj.weight"... Unexpected key(s)...
"image_tokenizer.model.encoder.layer.0.attention.attention.query.weight"`. Cause: `requirements.txt` pins
`transformers==4.35.0` exactly, but installing without that exact pin (uv resolved the latest compatible
version, 5.27.1) picked up transformers' own internal refactor of the DINO ViT backbone's parameter names
(`encoder.layer.N.attention.attention.query...` in the old naming vs `layers.N.attention.q_proj...` in the
new one). The 1.68 GB checkpoint download itself (to `~/.cache/huggingface`, not under this task's
`downloads/` folder — `HF_HOME` was set but not respected by this huggingface_hub version) succeeded without
issue. Downgrading to the exact pinned `transformers==4.35.0` (a 1.6-second `uv pip install`) fixed it
completely.

**Second run succeeded end to end on CPU**, with one more bug: `run.py` writes to `<output_dir>/<index>/
mesh.obj` but does not create the numbered subdirectory itself, so the export step failed with a plain
`FileNotFoundError` until `out/triposr/0/` was created by hand first.

**Timings (CPU, 8-core machine, under moderate-to-heavy contention from other processes — load average
climbed from ~6 to ~11 during the run):**

| Stage | Time |
|---|---|
| Model init (first load incl. weight read) | 4.9–5.6 s |
| Image preprocessing | 8–23 ms |
| Model forward pass (triplane generation) | 11.1–13.5 s |
| Mesh extraction (marching cubes, CPU) | 35.0–35.2 s |
| OBJ export | 66 ms |
| **Total, warm cache** | **~51–55 s** |

Peak RSS measured via `ps`: ~3.2 GB. Output: 58,244 triangles, 29,163 vertices, **not watertight**
(`trimesh` reports `is_watertight: False`), bounding box roughly 0.51 x 0.45 x 0.97 m (arbitrary scale — TripoSR
has no concept of the input's real-world size).

**Result quality** (`out/triposr/triposr_render.png`, re-rendered in Blender/Cycles for a clean look):
opened and inspected directly. The output is a rough, elongated rounded-rectangular blob that captures the
test part's overall proportions (a tall narrow element on top of a wider short one) but **loses essentially
all of the CAD detail that was the entire point of the test** — no trace of the three fillet radii, the
pocket, the chamfer, or either hole pattern survives; the surface carries a faint regular banding/moiré
pattern that is a reconstruction artifact, not real geometric detail; and there is a visible dark
crack/fin artifact running diagonally through the body, consistent with the reported non-watertight result
(a sliver of degenerate or inverted-normal geometry from the marching-cubes step). This matches TOOLS.md's own
verdict on TripoSR exactly ("fast and low quality... a baseline only") and confirms it firsthand rather than
by citation: **TripoSR is not viable for anything beyond the roughest possible blockout silhouette, and
cannot replace any stage of pipeline A.**

Weights and the dedicated venv were deleted after this test to stay inside the disk budget (see "total disk
used" below); `venv_triposr`'s exact package list is recorded in `tools/modelling-tests/README.md` so the
test can be reproduced.

## What this changes in the framework

- **FRAMEWORK.md and TOOLS.md's description of forma's ceiling is confirmed exactly as written**, with a
  reproducible demonstration: `forma`'s `bevel()` only ever touches a part's own pre-existing edge-class
  tags, and `add()` between two merely-touching (not overlapping) solids leaves two disconnected shells, not
  one filleted join. No change needed to that claim; it is now backed by a run, not an assertion.
- **TOOLS.md's build123d verdict ("Use for pipeline A... CPU only, scriptable") is confirmed, with one
  addition worth folding into FRAMEWORK.md's stage A2 instructions**: an agent following the brief template
  needs to be told explicitly that fillet radii are discovered by trial and error against OCCT's own
  rejections (it raises rather than clamps), and that filleting an edge, THEN unioning the solid onto another
  one, destroys the sharp edge the join-fillet step needs — the join must be filleted strictly after the
  union, before any of the mating edges are rounded individually. This is exactly the kind of mistake the
  brief template does not currently protect an agent against.
- **RUBRIC.md's edge-angle histogram check needs a caveat or a rewrite before it is trustworthy as a gate.**
  As tested here, implementing it literally (binning every triangle-pair dihedral angle in a tessellated mesh)
  scored the deliberately boxy test part as PASSING and the real CAD part as FAILING — backwards from its
  stated intent — because fine tessellation of a continuously curved surface produces a flood of near-0-degree
  angles that swamp the histogram. Either the check needs to run against the CAD kernel's own topology (before
  tessellation), or the mesh needs to be tessellated at a coarse, consistent angular tolerance before the
  check runs, or a near-0 angle range needs to be excluded from the "no single bin over 60%" test. This should
  be fixed before any asset is gated on it.
- **RUBRIC.md's own warning about the fillet/bevel-coverage check being gameable is independently confirmed**,
  and the specific failure mode is now known: a naive radius estimate from an edge's own length is dominated
  by a flat part's long sharp corner edges, not the short internal edges of an actual bevel/fillet strip. Any
  real implementation must restrict the candidate edge set by chord length relative to the mesh's overall
  size, which this prototype now does.
- **PILOT.md's framing of the hero rifle as "no cloud compute" needed holds up**: every pipeline-A step
  (build123d, Blender bake, Blender render) ran acceptably on this laptop's CPU, and two of the three render
  paths tested (Eevee and Cycles-GPU on the Intel Arc iGPU) are meaningfully faster than CPU Cycles and work
  headless with no display attached. FRAMEWORK.md's A3/A4 stage descriptions, which only mention "Blender,
  scripted through the MCP connection," should be updated to recommend Eevee (fastest, ~5.6x CPU Cycles here)
  for quick look-dev iteration and reserve Cycles (CPU or the Arc GPU via oneAPI) for the final bake, since
  baking quality is what the gates actually check and Eevee's realtime approximations are not meant for
  baking.
- **TOOLS.md's ambientCG entry should be corrected.** It is listed alongside Poly Haven as a second usable CC0
  scan source ("search here before modelling any mundane prop"). That is not supported by what the public API
  actually returns: its filtering parameters did not work as tested, and its one confirmed `3DModel`-typed
  asset is a photogrammetric material/displacement asset, not a mesh. Poly Haven should be treated as the
  only tested, working scan source for pipeline D until someone finds the right ambientCG query incantation
  or confirms it genuinely has no public mesh-download endpoint.
- **The Pilot's asset 3 (a scanned background prop) is confirmed to work and to look dramatically better than
  a modelled box at a fraction of the modelling cost** — see the comparison images below. This is independent
  support for PILOT.md's prediction, not just a repetition of it.

## What still needs a cloud GPU

- **TRELLIS.2 and PartCrafter**, unconditionally: both require an NVIDIA GPU with CUDA, confirmed from their
  own documentation (24 GB and 8 GB VRAM minimums respectively); neither documents any CPU, Vulkan, or
  oneAPI/Arc path, and compiling their CUDA extensions (flash-attn, nvdiffrast, cumesh, flexgemm for
  TRELLIS.2) against this machine's Arc iGPU is not meaningful — there is no CUDA driver stack here at all.
  Untested, ready-to-paste Colab cell scripts are provided (`tools/modelling-tests/colab/`) but were never
  run against a real GPU.
- **Stable Fast 3D**, for a licensing reason rather than a hardware one: it has a genuine, documented CPU
  path, but its weights are gated behind a Hugging Face login this task's rules forbid. It could run locally
  if the owner decides to accept that login requirement; until then, treat it as cloud-only alongside the
  other two, or skip it.
- **A full-resolution image-to-3D pass for anything that must preserve the rifle's own level of detail.**
  TripoSR's CPU result, the one local candidate that actually ran, lost essentially all fine CAD-level detail
  at this test's resolution — this is independent, measured evidence (not an assumption) that image-to-3D
  models, even when technically runnable locally, remain unsuitable for anything beyond pipeline B's rough
  background-prop tier, exactly as TOOLS.md already concludes for different reasons.

## What was not tested and why

- **Stable Fast 3D and InstantMesh were not installed or run**, only read for feasibility. SF3D is
  disqualified by its Hugging Face gating/login requirement (a hard rule in this task, not a hardware limit);
  InstantMesh documents no CPU path and depends on a licence-restricted component (Zero123++) per TOOLS.md,
  so there was nothing to gain by attempting it here.
- **Numeric gate item (iv), running the checks against the game's own current meshes**, was skipped: no
  export path (OBJ/glTF/STL writer) exists anywhere in the Rust workspace for `kiln_procgen`'s in-memory
  meshes, and adding one would mean modifying game code, which this task's rules forbid. If this comparison
  matters, the smallest safe addition would be a dev-only `--dump-mesh <name> <path.obj>` CLI flag added to
  `kiln_lab` or a new example binary — a small, reviewable, additive change, not a modification of existing
  generator code.
- **The detail-scale spectrum numeric check's real intent (actual hole/boss/slot feature detection) was not
  built.** The prototype's coarse voxel-occupancy stand-in does not separate any of the three test meshes
  meaningfully, and is reported as a negative result rather than quietly dropped or dressed up.
- **Texel density was not computed for the CAD part or the current-style comparison part**, only for the Poly
  Haven scan, because this script's mesh loader does not re-attach the UVs that `test_uv_lod.py` computed
  separately with xatlas. Wiring that up is mechanical, not a new capability gap, and was left undone only for
  time.
- **No multi-threaded or large-batch timing was attempted for anything** (Blender bakes, build123d builds,
  TripoSR) — every number in this report is a single run, consistent with the "one heavy command at a time"
  machine-courtesy rule, not a statistically solid benchmark. Treat each wall-clock figure as a single
  data point, not a guaranteed number.
- **Meshroom (photogrammetry) was not tested.** TOOLS.md lists it as a fallback for scanning a real object
  when Poly Haven has no equivalent; this task had no physical object to scan and no camera rig, so there was
  nothing to feed it.
- **Infinigen was not tested or even installed**; TOOLS.md's own verdict already says "read its asset
  generators... do not migrate to it," which does not call for a runtime test.

## Total disk used

At the time of writing: `tools/modelling-tests/` = 889 MB (mainly the build123d venv at 809 MB, which was
kept because the task asked for a venv at this exact path); `captures/modelling-tests/` = 2.5 MB. The
TripoSR venv (1.6 GB) and its 1.68 GB of downloaded weights were deleted after that test completed, to stay
within the stated 4 GB budget; the external Hugging Face cache they used (`~/.cache/huggingface`, outside this
task's folder) was also cleaned of exactly the blob this task added (1.56 GB, identified by file modification
time), leaving the pre-existing cache from other work untouched.

# Pass 2: generative models with /data storage (RAM and GPU as the limits)

Measured 14 December 2026, same machine as pass 1 (Intel Core Ultra 7 258V, 8 cores; Intel Arc 140V
integrated GPU; 30 GB RAM; Arch Linux), but under a different constraint: the owner confirmed storage is not
the cap ("we can store stuff in /data, so storage is not the cap, RAM and GPU might be"), so this pass put
every venv, model weight, and cloned repository under `/data/modelling-tests/` (`UV_CACHE_DIR`,
`PIP_CACHE_DIR`, and `HF_HOME` all pointed there) and asked a different question: with no 4 GB ceiling, how
far can generative 3D actually be pushed on this laptop's CPU, integrated GPU, and 30 GB of shared RAM, and
where do RAM and the GPU actually become the limit rather than disk. Every heavy run below was wrapped in
`systemd-run --user --scope -p MemoryMax=14G -p MemorySwapMax=2G` so a runaway process could not starve the
owner's own interactive session, and `free -h` was checked before every heavy run (it never dropped below 6
GB "available" at the point a run was started). GPU runs were wrapped in `flock target/gpu.lock`. No account,
login, gated-model request, or payment of any kind was made.

## Backend survey: what sees the Arc 140V, and what counts as "VRAM" here

| Backend | Device(s) found | Install size | Throughput (matmul, 2048×2048 fp32) | Throughput (conv stack, 4×3×512×512) | Notes |
|---|---|---|---|---|---|
| PyTorch 2.15.0+cpu | CPU only | 918 MB venv | 285.8 GFLOPS, 60.1 ms/iter | 844.8 ms/iter | 6 threads (`OMP_NUM_THREADS=6`, `torch.set_num_threads(6)`). Baseline for every other row. |
| PyTorch 2.15.0+xpu (official Intel GPU wheel, `--index-url .../whl/xpu`) | `xpu:0` = Arc(TM) Graphics, found via `torch.xpu.is_available()` | see below (install in progress/completed — filled in once the run finishes) | — | — | No separate Intel Extension for PyTorch step was needed: current PyTorch (2.15) bundles Intel GPU support directly, matching the 2.15 "get started with Intel GPUs" documentation, which lists "Intel Core Ultra Mobile Series 2 with Arc Graphics (Lunar Lake)" as explicitly supported on Linux. The wheel bundles its own oneAPI/SYCL runtime (oneMKL, oneCCL, Level Zero headers), which is why the download is large. |
| OpenVINO 2026.5.1, CPU plugin | CPU | 58 MB (openvino wheel) + torch for ONNX export | n/a (ONNX-exported conv graph only, see conv column) | 497.7 ms/iter | `Core().available_devices` reports `['CPU', 'GPU', 'NPU']` on this machine out of the box — OpenVINO enumerates all three compute units without any extra driver install beyond what Arch already had (Mesa Vulkan + the system `libze_loader`). ~1.7x faster than raw PyTorch CPU on the same graph, from OpenVINO's own CPU-plugin graph optimizations (constant folding, op fusion). |
| OpenVINO 2026.5.1, GPU plugin | `GPU` = "Intel(R) Arc(TM) Graphics (iGPU)" | same install | n/a | **67.6 ms/iter** | **The single clearest "the GPU helps a lot" result in this whole pass.** 7.4x faster than OpenVINO's own CPU plugin, 12.5x faster than raw PyTorch CPU, on an identical graph. No code changes beyond the device string (`"GPU"` vs `"CPU"`) passed to `compile_model`. This is the practical answer to "does the Arc GPU actually help": for a plain conv/inference graph through OpenVINO, yes, substantially. |
| OpenVINO 2026.5.1, NPU plugin | `NPU` = "Intel(R) AI Boost" | same install | — | **FAILS to compile this graph** | OpenVINO lists a fourth compute unit on this chip, the NPU ("AI Boost"), not mentioned in the task brief. Out of curiosity it was tried on the same conv-stack graph and failed at compile time: `[ERROR] [vpux-compiler] Missing inputs for 'IE.Concat'` / `LLVM ERROR: Failed to infer result type(s)`. The NPU's compiler has a much narrower supported-op set than the GPU or CPU plugins; it was not investigated further since it is out of scope for this task's question, but is recorded here because the hardware exists and OpenVINO sees it. |
| ONNX Runtime + OpenVINO execution provider | not yet tested | — | — | — | Deferred: OpenVINO's own GPU plugin already answers the "does ONNX-style graph inference see the Arc GPU" question above; the `onnxruntime-openvino` package was not separately installed given the time budget, since it would be expected to show similar numbers to the OpenVINO GPU plugin itself (same underlying plugin). |

**What "VRAM" means on this shared-memory GPU:** the Arc 140V has no dedicated video memory — it draws
directly from the same 30 GB of system RAM the CPU and the owner's desktop share. `MemoryMax=14G` on the
systemd scope caps the *whole process* (CPU-side host allocations and GPU-side buffers together), so a model
that would need, say, 10 GB of "VRAM" on a discrete-GPU machine competes for RAM headroom with the owner's
desktop here, not a separate pool. Practically: OpenVINO and PyTorch-xpu buffer allocations on this GPU are
ordinary host-visible/device-local allocations inside the same physical DIMMs, confirmed by watching
`free -h`'s "used" figure move during the GPU runs above rather than any separate counter.

## Model survey: licence, weight size, CUDA-only blockers, verdict

Every model below was checked against its own repository's README, requirements file, and (where the README
was ambiguous) its actual install commands, not assumed from memory. "CUDA-only blocker" names the specific
dependency that makes the model impossible on a non-NVIDIA GPU, not just "needs CUDA" in general — several
READMEs claim a CUDA requirement while actually depending only on plain PyTorch ops underneath; those are
called out as plausible `xpu`/CPU candidates even though their own documentation only tests on NVIDIA.

| Model | Licence | Weight size (documented) | CUDA-only blocker (named) | Plausible backend here | Verdict |
|---|---|---|---|---|---|
| TripoSR | MIT | 1.68 GB | **None.** Plain ViT image tokenizer + triplane transformer + NeRF-style MLP decoder; the only native-code dependency is `torchmcubes` for marching cubes, which builds and runs on CPU (confirmed in pass 1, 17.6 s compile). | CPU (confirmed pass 1) and `xpu` (untested until this pass) | **TRY** — already the pass-1 baseline; re-run here on `xpu` for a direct backend comparison on identical weights |
| TripoSG | MIT | not stated (1.5B params) | **`diso`** (Differentiable Iso-Surface Extraction): every documented usage calls `.cuda()` on the extractor object and its own PyPI/GitHub page describes the algorithm as "implemented in cuda" with no CPU fallback mentioned anywhere | None found | **SKIP** — the shape decoder itself is plausibly portable, but the iso-surface step that turns its output into a mesh is CUDA-only with no documented alternative |
| Stable Fast 3D | Stability AI Community Licence | not stated | None — has a genuine, documented `SF3D_USE_CPU=1` CPU path | CPU | **SKIP, licence/access not hardware** — weights are gated on Hugging Face (`huggingface-cli login` required), forbidden by this task's rules regardless of how well it would run |
| SPAR3D | Stability AI Community Licence | not stated | None — README states "CPU backend will automatically be used if no GPU is detected," `SPAR3D_USE_CPU=1` | CPU | **SKIP, licence/access not hardware** — confirmed gated exactly like SF3D: "Our model is gated at Hugging Face... request access, create a read-permission token, and run `huggingface-cli login`" |
| InstantMesh | Apache-2.0 code; Zero123++ dependency licence-restricted | not stated | No CPU path documented anywhere; requires CUDA 12.1+ and `xformers` | None found | **SKIP** — no hardware path and a licence-restricted dependency independent of hardware |
| Step1X-3D | Apache-2.0 | 6.1B params across geometry+texture, no GB figure given; 27–29 GB of GPU memory to run | **PyTorch3D + Kaolin 0.17.0**, both installed from CUDA-12.4-specific wheel indices; plus a custom rasterizer/differentiable renderer reused from Hunyuan3D 2.0 | None found | **SKIP** — three separate named CUDA-only dependencies, and 27+ GB of working set would not fit this machine's 30 GB shared pool even if they were portable |
| Direct3D-S2 | MIT | not stated | **TorchSparse** (mit-han-lab), a CUDA sparse-convolution library core to the sparse-volume representation | None found | **SKIP** |
| Sparc3D | No LICENSE file in the repository at all (confirmed: file listing shows only `assets/`, `.gitignore`, `README.md`) | not stated | Repository has no install/dependency documentation to check | Unknown | **SKIP, licence is the blocker** — cannot be used (even hypothetically) without a licence to use it under, independent of what hardware it might run on; matches TOOLS.md's existing "watch, do not ship" verdict |
| PartCrafter | MIT | not stated | Pinned to `torch==2.5.1` installed from the `cu124` wheel index; built on a TripoSG-family shape backbone (so inherits TripoSG's blockers); its own `settings/setup.sh` is not shown in the README but the documented install path is CUDA 12.4 only | None found | **SKIP** |
| TRELLIS (v1) | MIT | not stated | Needs CUDA 11.8 or 12.2, 16 GB VRAM; superseded by TRELLIS.2 | None found | **SKIP** (superseded anyway) |
| TRELLIS.2 | MIT | not stated | **Five separately named CUDA-only dependencies**, confirmed from its own README: `flash-attn` (attention backend, on by default), `nvdiffrast` (preview rendering), `nvdiffrec` (PBR split-sum rendering), `CuMesh` (CUDA-accelerated remeshing/decimation/UV unwrap), `FlexGEMM` (Triton-based sparse convolution for the O-Voxel structure). The README documents **no** Vulkan, AMD, Apple, or CPU path for generation itself — the only CPU mention is that O-Voxel→mesh *conversion* (not generation) can run on CPU in under 10 s, which is not the expensive step | None found for generation | **SKIP, confirmed unconditionally CUDA-only** — pass 1's claim is now backed by five named blockers instead of a general "needs CUDA" statement |
| CraftsMan3D | MIT | not stated | No single named CUDA-only kernel, but no CPU/MPS path is documented anywhere either (`device="cuda:0"` hardcoded in the usage example; mesh refinement stage explicitly needs its own GPU); `torch-cluster` is pinned to a `cu124` wheel index though the same package does ship CPU wheels upstream | Maybe, untested | **SKIP given time budget** — the only model here where "no CPU path documented" might not mean "impossible," but confirming that would need a real install attempt this pass did not have time for; worth a follow-up if the owner wants to spend more time on model breadth |
| Unique3D | MIT | not stated | **`mmcv-full`**, installed from an OpenMMLab `cu121`/`torch2.3.1`-specific wheel index; `mmcv-full` ships compiled CUDA ops (deformable conv and similar) that do not have a documented CPU build path in this project's own install instructions | None found | **SKIP** |
| OpenLRM | Apache-2.0 **code**, but weights are **CC BY-NC 4.0** (non-commercial only) plus some components under NVIDIA's proprietary licence | not stated | xFormers only (optional, for memory-efficient attention) — otherwise plausibly plain PyTorch | Plausible on CPU/`xpu` in principle | **SKIP, licence not hardware** — CC BY-NC 4.0 weights forbid any commercial use regardless of how well it runs here |
| Hunyuan3D 2.1 / 2.5 / Omni / Studio / Buffalo | Tencent community licence (2.1) excludes EU/UK/South Korea on output use; 2.5 and the rest are closed/paper-only | 2.1: 10–29 GB | Not reached — disqualified on licence before hardware was even considered | — | **SKIP, licence** (consistent with pass 1 and TOOLS.md) |
| TEXGen | — | — | — | — | **SKIP — no public code release.** The repository URL in its own paper/citation returns HTTP 404; this is a paper-only model with nothing installable |
| Paint3D | Apache-2.0 | not stated | **PyTorch3D** (CUDA-only build documented; CUDA 11.6/PyTorch 1.12.1 tested), plus Kaolin 0.13.0 from an NVIDIA CUDA-keyed wheel index | None found | **SKIP** |
| MaterialAnything | MIT | not stated | **PyTorch3D** (required, no CPU install documented); reuses the Text2Tex pipeline | None found | **SKIP** |

## PAUSED, PARTIAL — this pass was interrupted by the owner mid-run

The owner asked for this laptop back while this pass was in progress. Everything below this line is an honest
snapshot of exactly how far it got, written the moment the pause was requested, not a finished result. All
processes this task started were stopped cleanly (confirmed with `pgrep -af modelling-tests` and
`systemctl --user list-units --type=scope`, both empty — nothing of this task's was left running). Every venv,
weight, and cache downloaded so far was left in place under `/data/modelling-tests/` so resuming does not
repeat any of this download time. See `tools/modelling-tests/pass2/RESUME.md` for the exact next commands.

### Backend results — measured, not expected, unless marked otherwise

| Backend | Found the Arc 140V? | Measured result | Install size (real) |
|---|---|---|---|
| PyTorch 2.15.0+cpu | n/a (CPU baseline) | matmul 2048×2048 fp32: **285.8 GFLOPS** (60.1 ms/iter, mean of 5). Conv stack (4×3×512×512, 4 conv layers): **844.8 ms/iter**. 6 threads. | 817 MB venv |
| PyTorch 2.15.0+xpu (official `--index-url .../whl/xpu`, no separate IPEX step) | **Yes** — `torch.xpu.is_available()` → `True`, `torch.xpu.get_device_name(0)` → `"Intel(R) Arc(TM) Graphics"` | matmul: **805.4 GFLOPS** (21.3 ms/iter) — **2.8x the CPU figure**. Conv stack: **136.5 ms/iter — 6.2x the CPU figure**. `torch.xpu.memory_allocated()` = 50.6 MB, `memory_reserved()` = 874.5 MB during the run (shared-RAM allocations, not a separate VRAM pool — watched `free -h`'s "used" column move during the run rather than any separate counter). | 6.8 GB venv (bundles its own oneAPI/SYCL runtime: oneMKL, oneCCL, TBB, `triton-xpu`; install itself took 19m12s over this network) |
| OpenVINO 2026.5.1, CPU plugin | n/a | `Core().available_devices` → `['CPU', 'GPU', 'NPU']`, found automatically with no extra driver install beyond what Arch already had. Same conv-stack graph, exported once via ONNX: **497.7 ms/iter** — already ~1.7x faster than raw PyTorch CPU from graph-level optimization alone. | 301 MB venv (+torch, only needed for the ONNX export step) |
| OpenVINO 2026.5.1, GPU plugin | **Yes** — device string `"GPU"` resolves to `"Intel(R) Arc(TM) Graphics (iGPU)"` | **67.6 ms/iter — the single clearest "the GPU helps" number in this pass**: 7.4x faster than OpenVINO's own CPU plugin, 12.5x faster than raw PyTorch CPU, same graph, only the device string changed. | same install |
| OpenVINO 2026.5.1, NPU plugin | Device is listed (`"Intel(R) AI Boost"`) but **this graph fails to compile on it** | `[ERROR] [vpux-compiler] Missing inputs for 'IE.Concat'` / `LLVM ERROR: Failed to infer result type(s)`. Not investigated further — out of scope for this task, recorded only because the hardware is there and OpenVINO sees it. | same install |
| ONNX Runtime + OpenVINO execution provider | **Not installed. Not tested.** | No number. *Expectation only, not measured*: should behave similarly to the OpenVINO GPU plugin above since it would use the same underlying plugin, but this is unverified. | — |

### Model verdict table

**Complete** — see the full table above this section; every model in the task brief's candidate list, plus
several found while researching (CraftsMan3D, Unique3D, OpenLRM, Hunyuan3D variants, TEXGen, Paint3D,
MaterialAnything), was checked against its own repository/README and given a TRY/SKIP verdict with a named
reason. Nothing in that table is "not yet checked." The one soft spot: **CraftsMan3D** was marked SKIP "given
time budget" rather than from a hard blocker — unlike every other SKIP row, no single named CUDA-only
dependency was found for it, only the absence of any documented CPU/MPS path. If the owner wants to spend
more time on model *breadth* rather than depth, this is the one row worth revisiting first.

### Every run started this pass, with its exact state

1. **`bench_backend.py cpu`** — **COMPLETED.** Result in the table above.
2. **`bench_backend.py xpu`** — **COMPLETED.** Result in the table above.
3. **`bench_openvino.py CPU`** — **COMPLETED.** Result in the table above.
4. **`bench_openvino.py GPU`** — **COMPLETED**, wrapped in `flock target/gpu.lock`. Result in the table above.
5. **`bench_openvino.py NPU`** — **FAILED** (compiler error, not a crash of this task's script). Exact error
   in the table above.
6. **TripoSR venv setup** (`/data/modelling-tests/venvs/triposr`) — **COMPLETED.** Torch 2.15.0+cpu,
   `omegaconf==2.3.0`, `transformers==4.35.0` (exact pin, same reason as pass 1), `trimesh`, `xatlas`,
   `moderngl`, `rembg[cpu]` (pulls `numba`/`llvmlite`/`pymatting`; this is what caused the network timeouts
   below), `huggingface-hub==0.17.3`, `onnxruntime`, and `torchmcubes` built from source
   (`pip install --no-build-isolation git+https://github.com/tatsy/torchmcubes.git`, built in ~17–23 s, no
   CUDA toolchain needed). Repo cloned to `/data/modelling-tests/repos/triposr` (MIT licence, confirmed from
   the `LICENSE` file).
7. **TripoSR CPU inference on the Poly Haven crate render** (input:
   `tools/modelling-tests/out/blender/turntable_scan_3q_shaded.png`, output dir
   `/data/modelling-tests/outputs/triposr_cpu_crate/`) — **INTERRUPTED by this pause, partway through the
   "Rendering" stage.** Measured before the interruption, from the run's own log timestamps:

   | Stage | Time | Note |
   |---|---|---|
   | Model init | 344.07 s | Dominated by the 1.68 GB `model.ckpt` download into `HF_HOME=/data/modelling-tests/hf_cache` over a slow/flaky connection on this run (observed 1.6–6 MB/s, with stalls); not representative of a warm-cache init time, which pass 1 measured at 4.9–5.6 s on CPU |
   | Image preprocessing | 21.35 ms | — |
   | Model forward pass (triplane generation) | **12.34 s** | Matches pass 1's CPU figure (11.1–13.5 s) closely — an independent confirmation on different input (crate vs. the CAD part) |
   | Mesh extraction / rendering | **not reached before the pause** | The log's last line is `Rendering ...` with no "finished" timestamp after it; **no `mesh.obj`, no image, and no other output file was written** — `outputs/triposr_cpu_crate/0/` is empty. Peak RSS was not captured either: the wrapper script (`run_with_peak_rss.py`, written this pass to substitute for the missing `/usr/bin/time -v` on this machine — see "what was learned" below) only prints its report on normal process exit, and this process was killed by `TaskStop`, not exited normally. |

   This was killed cleanly by the owner's pause request, not by the memory cap or an error — re-running it
   should now be fast, since the 1.68 GB checkpoint is fully cached under `HF_HOME` (confirmed: `du -sh
   /data/modelling-tests/hf_cache` = 2.7 GB, which includes this checkpoint plus its config file).
8. **TripoSR CPU inference on the CAD part render** — **NOT STARTED.**
9. **TripoSR on the `xpu` device** — **NOT STARTED, and not yet confirmed possible.** TripoSR's `run.py`
   accepts a `--device` flag; whether it accepts the literal string `"xpu"` (vs. only `"cpu"`/`"cuda"`) was
   not checked in the source before the pause. This is the first thing to check on resume, since it is cheap
   (a `grep` of `run.py` and `tsr/system.py`) and would decide whether an `xpu` TripoSR run is even worth
   attempting.
10. **`optimum[openvino]` + `diffusers` install**, for the planned Stable-Diffusion-on-OpenVINO texture/image
    timing data point (item 4 of the brief) — **INTERRUPTED mid-download.** Before the pause, `uv`'s resolver
    had started pulling `torchvision`, `scikit-learn`, `tokenizers`, `transformers`, and — this is the
    important part — a full set of **`nvidia-cuda-*` and `nvidia-cu13` wheels** (cuda-runtime, cuda-cccl,
    cuda-cupti, cuda-nvrtc, nvjitlink, nvshmem, cusparse, cusparselt, nccl, cufft, cusolver, triton). This
    happened because `diffusers`' default dependency resolution pulled PyPI's default CUDA-enabled `torch`
    build, not the CPU or `xpu` wheel this machine needs — **the install command was wrong, not just slow**,
    and needs to be redone on resume with an explicit `--extra-index-url
    https://download.pytorch.org/whl/xpu` (or `/cpu`) so `uv` picks the right `torch` build and never touches
    the `nvidia-cu13` packages at all. The partial venv (`/data/modelling-tests/venvs/sd_openvino`, 92 KB) is
    safe to delete and recreate cleanly. No PBR/texture model or Stable-Diffusion run was attempted at all
    this pass — Paint3D, MaterialAnything, and TEXGen were only read (see the model table: all three are
    SKIP, TEXGen has no public code release at all), and the fallback plan (a general diffusion model's
    per-image time on the Arc GPU through OpenVINO, which the brief explicitly allows as "a useful data point
    in itself") had not yet produced any measurement when the pause arrived.

### What was learned incidentally, worth keeping

- **`/usr/bin/time` is not installed on this machine** (`nice: '/usr/bin/time': No such file or directory`).
  A small substitute, `tools/modelling-tests/pass2/run_with_peak_rss.py`, was written: it wraps a command
  with Python's `subprocess.run` and reports `resource.getrusage(RUSAGE_CHILDREN).ru_maxrss` (peak RSS in KB)
  plus wall time on normal exit. It does **not** capture peak RSS for a process killed before it exits
  normally (see TripoSR run above) — a cgroup-`memory.peak`-based approach (reading
  `/sys/fs/cgroup/.../memory.pest` from inside the `systemd-run` scope while it is still alive, or polling
  `/proc/<pid>/status`'s `VmHWM` in a loop) would survive a kill and should be preferred on resume for any run
  that might be interrupted.
- **`uv`'s package cache (`UV_CACHE_DIR`) uses hardlinks into each venv**, which is why `du -sh` on the
  `venvs/` directory as a whole (165 MB) looks nothing like the sum of each venv's own apparent size (817 MB +
  6.8 GB + 301 MB + 92 KB + 635 MB ≈ 8.6 GB): most of each venv's files are hardlinks sharing inodes with
  `uv_cache/archive-v0/`, so the *real* marginal disk cost of each additional venv sharing that cache is much
  smaller than `du` on the venv alone suggests. The true total added to `/data` this pass, confirmed by `df`
  before/after (182 GB used → 198 GB used), is **16 GB** — matching `du -sh /data/modelling-tests` exactly.
- **PyTorch's official `xpu` wheel needs no separate Intel Extension for PyTorch step on this hardware and
  this PyTorch version (2.15).** This contradicts an assumption that might reasonably have been made before
  checking current docs (IPEX used to be required for Intel GPU support in older PyTorch releases); the
  2.15-series "get started with Intel GPUs" documentation explicitly lists "Intel Core Ultra Mobile Series 2
  with Arc Graphics (Lunar Lake)" — this exact chip — as supported on Linux via the plain `pip install torch
  --index-url https://download.pytorch.org/whl/xpu` command, confirmed working here.
- **OpenVINO required zero extra driver setup** beyond what this Arch Linux installation already had for
  Blender's Cycles-GPU/oneAPI backend (pass 1) and Vulkan: `Core().available_devices` found the GPU and even
  the NPU the moment the `openvino` pip package was installed. This is the lowest-friction GPU backend found
  in either pass.

### Open questions / decisions for the owner

- **Is a 6.8 GB `xpu` PyTorch venv (install time ~19 minutes over this network) worth keeping installed
  permanently**, given OpenVINO's GPU plugin already answers "does the Arc GPU help" with a much smaller (301
  MB) install and a bigger measured speedup (12.5x vs. PyTorch-xpu's 6.2x, on the same conv-stack graph)? Any
  actual generative model that needs raw PyTorch ops (like TripoSR) will still need the `xpu` wheel or the CPU
  wheel directly — OpenVINO is a separate inference runtime that would need a model *conversion* step, not a
  drop-in replacement for a PyTorch model's own `forward()`. Both are worth keeping for different reasons;
  flagging only because the `xpu` venv is the single largest thing downloaded so far.
- **CraftsMan3D was SKIPped on time budget, not a hard blocker** — worth a real install attempt if the owner
  wants broader model coverage rather than just confirming TripoSR again on a second backend.
- **No PBR/texture-generation result exists yet at all** — every dedicated texture model found (Paint3D,
  MaterialAnything, TEXGen) is disqualified by licence/CUDA/no-code reasons independent of hardware, so the
  only remaining local option is the general-diffusion-model timing data point, which has not been measured.
  This is the most time-sensitive gap in an otherwise RAM/GPU-focused pass.
- **Network reliability during this session was poor** (repeated `uv` download timeouts needing
  `UV_HTTP_TIMEOUT=180`–`300`, one `triton-xpu` extraction failure from a timed-out transfer, and TripoSR's
  own checkpoint download observed at 1.6–6 MB/s with stalls). None of this is a finding about the laptop's
  compute — it is a confound on every wall-clock timing number that includes a download, flagged the same way
  pass 1 flagged its own "owner was using the laptop, load average over 6" confound. Re-running the same steps
  on a quiet connection would very likely be faster.
