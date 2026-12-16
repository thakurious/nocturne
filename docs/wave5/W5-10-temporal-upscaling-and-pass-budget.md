# W5-10 — Temporal Upscaling High Preset & Pass-Budget Shrink

## Context & Goal
Per the owner's Wave 5 performance specification (`docs/WAVE5.md`, `ENGINE_REVIEW.md` §6), the **High** preset targets **60+ FPS @ 1920×1200** on integrated **Intel Arc 140V** (including headroom for Batch 4's dynamic 24-hour world/interior lighting and Wave 6+ features) by rendering internally at **~80% resolution (`render_scale = 0.80`)** and reconstructing to full output resolution via `Upscaler::Temporal` (`TaaPass` TAAU-lite), while **Ultra** remains native (`render_scale = 1.0`).

In parallel, we shrink waste in the heavy full-screen passes (`clouds`, `gtao`, `post`, `taa`) without regressing visual fidelity, and verify the exact speedup and image parity via `--ab` benchmarking and visual comparison captures.

## Owned Files (ONLY modify these files in `/data/nocturne`)
- `crates/nocturne_render/src/settings.rs`
- `crates/nocturne_render/src/passes/taa.rs`
- `crates/nocturne_render/src/shaders/taa.wgsl`
- `crates/nocturne_render/src/passes/clouds.rs`
- `crates/nocturne_render/src/shaders/clouds.wgsl`
- `crates/nocturne_render/src/passes/gtao.rs`
- `crates/nocturne_render/src/passes/post.rs`
- `crates/nocturne_render/README.md`

Do NOT touch `Cargo.toml`, `terrainscene.rs`, `grass.wgsl`, `gi.rs`, or `docs/WAVE5.md`. Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

## Exact Specification

### 1. High Preset Temporal Upscaling (`crates/nocturne_render/src/settings.rs`)
- In `RenderSettings::preset`:
  - `QualityPreset::High`:
    - `render_scale: 0.80` (1536×960 → temporally upscaled to 1920×1200, 64% pixel shading cost)
    - `upscaler: Upscaler::Temporal`
    - `sharpen: 0.36` (subtle contrast-adaptive restore for fine foliage/grass detail)
    - `drs_min_scale: 0.65`
  - `QualityPreset::Ultra`:
    - Explicitly set `render_scale: 1.0` (native resolution!), `sharpen: 0.20`, `drs_min_scale: 0.85`.
  - `QualityPreset::Medium`:
    - `render_scale: 0.80`, `upscaler: Upscaler::Temporal`, `sharpen: 0.38`, `drs_min_scale: 0.60`.
  - `QualityPreset::Low`:
    - Keep `render_scale: 1.0` (native; heavy passes are off).
- Keep `presets_are_monotonic_in_cost` unit test passing, and add a unit test `high_preset_upscales_temporally_and_ultra_is_native` asserting:
  - `High.render_scale == 0.80 && High.upscaler == Upscaler::Temporal`
  - `Ultra.render_scale == 1.0`

### 2. Crisp TAAU-Lite Reconstruction on Grass & Foliage (`passes/taa.rs` + `shaders/taa.wgsl`)
- Audit `passes/taa.rs` and `shaders/taa.wgsl` when `render_size < out_size` (`0.80` scale):
  - Verify `jitter()` uses the extended Halton sequence (`jitter_len(0.80, true) == 13`), centered cleanly in render-pixel coordinates, and that `TaaPass::record` reads `targets.hdr[0]` at `render_size` and writes `out_size` cleanly without off-by-half-texel UV drift (critical so sharp grass tips and tree trunks don't shimmer or soften!).
  - Ensure `taa.wgsl` handles upscaling with crisp neighbourhood variance clipping (no smearing on moving grass wind velocity vectors, no black halos around high-contrast dark tree silhouettes against bright sky).
  - Keep all existing `taa` unit tests passing and add/verify a unit test checking `jitter_len(0.80, true) >= 12` and `jitter_len(1.0, true) == 8`.

### 3. Pass-Budget Shrink (`passes/clouds.rs`, `shaders/clouds.wgsl`, `passes/gtao.rs`, `passes/post.rs`)
- **`CloudsPass` (`passes/clouds.rs` + `shaders/clouds.wgsl`):**
  - At `Level::Medium` (used by **High** preset), raymarch at **quarter render resolution** (`(render_size / 3)` or `(render_size / 4).max(1)` — use **`render_size / 3`** for crisp silhouettes with `2.25×` fewer pixels than half-res, and **`render_size / 2`** at `Level::High` / Ultra!).
  - Track the current `(render_size, quality)` in `CloudsPass` so resizing or switching quality cleanly reallocates `cloud_tex` only when dimensions change (zero per-frame allocations).
  - **Cache the `composite` bind group** keyed by depth-view identity / target resize (or avoid unnecessary recreations when targets haven't resized) and skip sky/cloud raymarching pixels in `cs_clouds` whose ray points below the horizon (`ray_dir.y <= 0.005`) early before any 3D noise fetch!
  - In `cs_clouds`, at `Level::Medium` keep `14` primary steps + `2` light steps (vs `28`/`3` at `High`) with blue-noise/IGN start-jitter so cumulus clouds look smooth and soft with ~50–65% lower GPU cost.
- **`GtaoPass` (`passes/gtao.rs`):**
  - Fix the existing dead-code compiler warning on `stub: wgpu::Texture` (`_stub: wgpu::Texture`) so `nocturne_render` builds with **0 warnings**.
  - Cache any per-frame bind groups if recreated unnecessarily, and confirm `gtao` runs cleanly at `render_scale = 0.80` (half of 1536×960 = 768×480 — automatic 36% bandwidth drop!).
- **`PostPass` (`passes/post.rs`):**
  - Verify bloom pyramid & exposure metering work cleanly when `render_scale = 0.80` (bloom reads `TaaPass` output at display resolution OR render resolution — keep clean and warning-free, zero wgpu validation errors).

### 4. Docs (`crates/nocturne_render/README.md`)
- Document High preset's `0.80` temporal upscaling default vs Ultra native `1.0`, and `CloudsPass`'s quality-scaled resolution.

## Acceptance Criteria
1. **A1 (Zero-warning build + full tests + docs):**
   - `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render -p nocturne_samples` — 100% pass, **0 warnings** in `nocturne_render`.
   - `nice -n 10 python3 tools/check_docs.py` — exit 0.
2. **A2 (A/B performance benchmark on `--scene terrain` @ 1920×1200 High DRS-off, 4 s pipelined):**
   - Run interleaved `--ab` comparing new High (`scale=0.80`) vs native (`--ab scale=1.0`) so CPU/GPU thermal/power state cancels out identically:
     `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --pipelined --size 1920x1200 --preset high --drs off --seconds 4 --ab scale=1.0`
   - Also run a standalone 4 s High (`scale=0.80`) bench and report `avg_fps`, `p99_ms`, and per-pass GPU breakdown (`gtao`, `clouds`, `grass`, `impostors`, `taa`, `post`).
   - Hard gate: **arm A (`0.80` High) must be >= 20% faster in total GPU ms than arm B (`1.0` native)** in the interleaved `--ab` run, AND **`clouds` GPU ms reduced by >= 40%** compared to half-res 16-step!
3. **A3 (Visual parity captures for orchestrator audit):**
   - Capture `grassland_low,forest_floor,forest,mountain_pines,desert_close` at `1920x1200` High (`scale=0.80`) into `/data/nocturne-scratch/w5-10/high_080/` and at `1920x1200` High `--set scale=1.0` into `/data/nocturne-scratch/w5-10/native_100/` (with `--converge 12`).
   - Confirm **0 wgpu validation errors** and compute mean abs RGB diff / PSNR between `high_080` and `native_100` (via a quick python one-liner) so we have both objective parity and visual inspection.
