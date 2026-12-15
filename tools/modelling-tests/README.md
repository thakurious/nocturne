# Modelling framework feasibility tests

Scripts and environments used to produce `docs/modelling-framework/FEASIBILITY.md`. All commands below assume
`cd` into this directory (`tools/modelling-tests/`) first.

## Environments

- `venv/` — Python 3.14, build123d + OCP + trimesh + xatlas + meshoptimizer + networkx. Created with:
  ```
  uv venv --python 3.14 venv
  uv pip install --python venv/bin/python build123d trimesh numpy xatlas meshoptimizer networkx
  ```
- `venv_triposr/` — Python 3.12 (torch has no 3.14 wheel yet), for the TripoSR CPU feasibility test only.
  Needs `transformers==4.35.0` EXACTLY (see FEASIBILITY.md) and `torchmcubes` built with
  `--no-build-isolation` against the already-installed torch:
  ```
  uv venv --python 3.12 venv_triposr
  uv pip install --python venv_triposr/bin/python torch --index-url https://download.pytorch.org/whl/cpu
  uv pip install --python venv_triposr/bin/python omegaconf==2.3.0 Pillow einops transformers==4.35.0 \
      trimesh xatlas moderngl rembg huggingface-hub imageio onnxruntime scikit-build-core cmake ninja pybind11
  uv pip install --python venv_triposr/bin/python --no-build-isolation "git+https://github.com/tatsy/torchmcubes.git"
  ```
  This venv plus the downloaded `model.ckpt` (~1.68 GB, landed in `~/.cache/huggingface` rather than under
  this directory — see FEASIBILITY.md) are large; delete both once you no longer need to re-run the test.

## Re-running each test

1. **build123d test part**: `venv/bin/python -I scripts/build_cad_part.py` → `out/cad_part/`
2. **forma**: `/data/gamedev/tools/forma-v0.4.6/bin/forma eval --scene --render out.png --critique --json
   downloads/test_part_in_forma3.forma` (copy of the `.forma` test files is in `downloads/`)
3. **Blender bake + LOD**: `nice -n 10 blender -b --python scripts/blender_bake_and_lod.py -- "$(pwd)"` →
   `out/blender/scene.blend` + bake PNGs
4. **Blender turntable**: `nice -n 10 blender -b --python scripts/blender_turntable.py -- "$(pwd)" CYCLES_CPU`
   (or `EEVEE` / `CYCLES_GPU` — wrap GPU runs in `flock ../../target/gpu.lock`)
5. **Poly Haven scan render**: `nice -n 10 blender -b --python scripts/blender_render_scan.py -- "$(pwd)"`
6. **Compose side-by-side comparisons**: `venv/bin/python -I scripts/compose_comparison.py` →
   `../../captures/modelling-tests/comparison_*.png`
7. **xatlas / meshoptimizer**: `venv/bin/python -I scripts/test_uv_lod.py`
8. **Numeric quality gates**: `venv/bin/python -I scripts/numeric_gates.py` → `out/gates/numeric_gate_results.json`
9. **TripoSR CPU test**: `venv_triposr/bin/python downloads/triposr_repo/run.py downloads/triposr_test_input.png
   --device cpu --output-dir out/triposr --model-save-format obj --no-remove-bg --render` (create
   `out/triposr/0/` first — the script does not create its own numbered output subdirectory, see
   FEASIBILITY.md)

## Known rough edges if you re-run these

- `numeric_gates.py`'s pass/fail booleans serialize as the strings `"True"`/`"False"` in the JSON output
  (a `json.dump(..., default=str)` side effect on numpy bool types), not real JSON booleans. Read them as
  strings or fix the serialization if you need real booleans downstream.
- The Blender scripts assume a specific object/material naming scheme from `blender_bake_and_lod.py`'s
  output `.blend` file; running `blender_turntable.py` standalone without that file will fail.
- `forma`'s `.forma` test files under `downloads/` reference the local `forma` binary at
  `/data/gamedev/tools/forma-v0.4.6/bin/forma`, not a path inside this repo.
