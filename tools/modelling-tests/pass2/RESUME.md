# Resume checklist — Pass 2 (generative 3D models, RAM/GPU as the limit)

Paused 14 December 2026 at the owner's request, mid-run, so they could get the laptop back. Nothing of this
task's was left running (`pgrep -af modelling-tests` and `systemctl --user list-units --type=scope` both came
back empty before the pause was reported as complete). Every download made so far was left in place under
`/data/modelling-tests/` specifically so resuming does not repeat any of it. Full narrative, measured numbers,
and the complete model verdict table are in
`docs/modelling-framework/FEASIBILITY.md`, section "Pass 2: generative models with /data storage (RAM and GPU
as the limits)" — this file is just the short, actionable version of the same "what's next" information.

## Source this first, every time

```bash
source /data/modelling-tests/env.sh
```

Sets `UV_CACHE_DIR`, `PIP_CACHE_DIR`, `HF_HOME` (all under `/data/modelling-tests/`), `OMP_NUM_THREADS=6`,
`MKL_NUM_THREADS=6`. Environment variables do **not** persist across separate shell invocations in this
harness — re-source it in every new command, don't assume it carries over.

## What's already installed (do NOT redownload these)

| Path | Size | State |
|---|---|---|
| `/data/modelling-tests/venvs/backend_bench` | 817 MB | Complete. PyTorch 2.15.0+cpu, for `bench_backend.py cpu`. |
| `/data/modelling-tests/venvs/backend_bench_xpu` | 6.8 GB | Complete. PyTorch 2.15.0+xpu (official Intel GPU wheel, bundles its own oneAPI/SYCL runtime). Confirmed working: `torch.xpu.is_available()` → `True` on this machine. |
| `/data/modelling-tests/venvs/openvino_bench` | 301 MB | Complete. `openvino==2026.5.1` + `torch` (CPU, for ONNX export only) + numpy + pillow. Confirmed: `Core().available_devices` → `['CPU','GPU','NPU']`. |
| `/data/modelling-tests/venvs/triposr` | 635 MB | Complete. Torch 2.15.0+cpu, `transformers==4.35.0` (exact pin — do not let a resolver pick a newer version, see pass 1/pass 2 for why), `omegaconf==2.3.0`, `trimesh`, `xatlas`, `moderngl`, `rembg[cpu]`, `huggingface-hub==0.17.3`, `onnxruntime`, and `torchmcubes` built from source. **Ready to run inference immediately, no further install needed.** |
| `/data/modelling-tests/venvs/sd_openvino` | 92 KB | **Incomplete / wrong.** Only the empty venv exists. The install command used (`uv pip install optimum[openvino] diffusers` with no `--extra-index-url`) started pulling a CUDA-enabled `torch` and a full `nvidia-cu13` wheel set, which this machine will never use. **Delete this venv (`rm -rf`) and recreate it** with an explicit index so `uv` picks the CPU or `xpu` torch wheel instead — see "Next commands" below. |
| `/data/modelling-tests/repos/triposr` | 64 MB | TripoSR repo, `git clone --depth 1`, MIT licence (confirmed from its own `LICENSE` file). |
| `/data/modelling-tests/hf_cache` | 2.7 GB | TripoSR's `model.ckpt` (1.68 GB) and `config.yaml`, fully downloaded. Re-running TripoSR inference will NOT need to re-download these. |
| `/data/modelling-tests/uv_cache` | 13 GB (apparent) | Package cache. Mostly hardlinked into the venvs above (see FEASIBILITY.md's "what was learned" note — `du` on `venvs/` as a whole is only 165 MB because of this). Includes the wasted CUDA-wheel downloads from the aborted `sd_openvino` install; safe to leave, safe to `uv cache prune` if space is ever tight. |
| `/data/modelling-tests/outputs` | 20 KB | Empty. No model has produced an output file yet — the one TripoSR run that got close to finishing was killed before it wrote anything. |

**Total under `/data/modelling-tests/`: 16 GB** (confirmed both by `du -sh /data/modelling-tests` and by `df`
before/after: 182 GB used → 198 GB used on `/data`). 83 GB still free on `/data` at pause time. Well inside
the 40 GB budget.

## Next commands, in the order they were about to run

1. **Check whether TripoSR's `run.py` accepts `--device xpu`** before attempting it (cheap, do this first):
   ```bash
   grep -n "device" /data/modelling-tests/repos/triposr/run.py /data/modelling-tests/repos/triposr/tsr/system.py
   ```
   If it only branches on `"cpu"` vs `"cuda"`, decide whether to patch a local copy (fine — it's a clone, not
   a system install) to also accept `"xpu"`, or skip this and keep TripoSR as a CPU-only comparison point.

2. **Re-run TripoSR CPU inference on the Poly Haven crate render** (was interrupted mid-"Rendering", weights
   are already cached so this should be much faster than the ~6-minute first attempt which was dominated by
   a slow download):
   ```bash
   source /data/modelling-tests/env.sh
   R=/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d
   rm -rf /data/modelling-tests/outputs/triposr_cpu_crate && mkdir -p /data/modelling-tests/outputs/triposr_cpu_crate/0
   free -h   # confirm at least 6 GB "available" before starting
   systemd-run --user --scope -p MemoryMax=14G -p MemorySwapMax=2G -- \
     nice -n 10 python3 "$R/tools/modelling-tests/pass2/run_with_peak_rss.py" -- \
     /data/modelling-tests/venvs/triposr/bin/python \
     /data/modelling-tests/repos/triposr/run.py \
     "$R/tools/modelling-tests/out/blender/turntable_scan_3q_shaded.png" \
     --device cpu --output-dir /data/modelling-tests/outputs/triposr_cpu_crate \
     --model-save-format obj --no-remove-bg --render
   ```
   For a run that might get interrupted again, prefer polling `/proc/<pid>/status`'s `VmHWM` or the
   `systemd-run` scope's `memory.peak` cgroup file in a loop instead of relying on `run_with_peak_rss.py`'s
   exit-time report, which is lost on a kill (see FEASIBILITY.md's "what was learned" note).

3. **Run the same TripoSR CPU inference on the CAD part render** (the harder test image, not yet attempted):
   ```bash
   # same pattern as above, input:
   "$R/tools/modelling-tests/out/blender/turntable_cad_bake_3q_shaded.png"
   # output dir: /data/modelling-tests/outputs/triposr_cpu_cad
   ```

4. **Import both TripoSR outputs into Blender and render them in the pass-1 turntable setup**, next to the
   input objects, then open the renders and describe them honestly (silhouette, surface noise, UVs/textures,
   triangle count, watertightness, usability tier) — this was the brief's step 3 and has not been done yet
   because no TripoSR run has finished.

5. **If CraftsMan3D is worth a real attempt** (see FEASIBILITY.md's "open questions" — it's the one SKIP
   verdict based on time budget rather than a hard blocker): clone it, check its `requirements.txt` and
   `setup.sh` directly rather than relying on the README summary already gathered, and decide TRY/SKIP from
   that.

6. **Fix and redo the OpenVINO Stable-Diffusion texture-timing install:**
   ```bash
   source /data/modelling-tests/env.sh
   cd /data/modelling-tests
   rm -rf venvs/sd_openvino
   uv venv --python 3.12 venvs/sd_openvino
   uv pip install --python venvs/sd_openvino/bin/python torch --index-url https://download.pytorch.org/whl/cpu
   uv pip install --python venvs/sd_openvino/bin/python "optimum[openvino]" diffusers
   ```
   Installing `torch` from the CPU (or `xpu`) index *first*, before `optimum[openvino]`/`diffusers`, should
   make `uv` reuse that pinned torch build instead of resolving its own CUDA-enabled default — verify this by
   checking that no `nvidia-cu13`/`nvidia-cuda-*` package appears in the install log before proceeding.
   Then pick a genuinely ungated, redistributable model (e.g. check `stabilityai/sd-turbo`'s actual
   anonymous-download behaviour — the model card does not mention gating but this was not independently
   verified by attempting a download, only by reading the page) and measure wall time per 512 px and, if
   RAM allows, 1024 px image on the `GPU` (OpenVINO) device, using the same `MemoryMax=14G` /
   `flock target/gpu.lock` pattern as every other GPU run this pass.

7. **Install `onnxruntime-openvino`** and re-run `bench_backend`-style timings through it if time allows —
   deferred this pass, expected (not measured) to resemble the OpenVINO GPU-plugin numbers already measured.

## Known gotchas already hit once — don't repeat them

- `uv`'s network calls in this session repeatedly timed out at the default 30 s; `export UV_HTTP_TIMEOUT=180`
  (or `300` for the largest wheels) before any `uv pip install` of a large package (torch, especially the
  `xpu` wheel which bundles oneAPI).
- `rembg` pulls in `numba`/`llvmlite`/`pymatting`, which are large downloads that timed out more than once —
  install it as its own separate `uv pip install "rembg[cpu]"` step after everything else succeeds, rather
  than in one combined command, so a timeout doesn't waste a from-scratch resolve of everything else.
- `/usr/bin/time` is **not installed** on this machine. Use
  `tools/modelling-tests/pass2/run_with_peak_rss.py` (wraps a command, reports wall time + peak RSS via
  `resource.getrusage`) instead — but note it only reports on a normal exit, not a kill (see above).
- Installing any package that depends on `torch` without first installing the CPU or `xpu` build yourself
  will pull PyPI's default CUDA build and the entire `nvidia-cu13` wheel set — always install `torch` first,
  explicitly, from the right `--index-url`.
