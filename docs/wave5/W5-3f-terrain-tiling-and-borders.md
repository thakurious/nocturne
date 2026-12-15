# W5-3f: Eliminate Macro/Micro Terrain Tiling Patterns & Domain-Warp Biome Borders

Read `AGENTS.md`, `docs/WAVE5.md`, and inspect:
- `engine/crates/nocturne_render/src/shaders/material_textures.wgsl` (lines 325–365: `world_overlays` / `GRUNGE_MACRO_SCALE`)
- `tools/lab/src/terrainscene.rs` (lines 240–300: `terrain_pbr_texture` & `uv_scale`)
- `engine/crates/nocturne_terrain/src/field.rs` & `blueprint.rs` (region weight evaluation)

Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Goal

Fix the last two visual artifacts spotted in the orchestrator's `review3` visual audit of all 8 biome captures:
1. **Eliminate the 182 m macro checkerboard grid visible in `overview.png` (`material_textures.wgsl`):**
   - In `world_overlays` (`material_textures.wgsl:346`), `g1 = textureSampleGrad(tex_grunge, mat_samp, uv * GRUNGE_MACRO_SCALE, ...)` tiles visibly every `181.8 m` when viewed from high altitude (`650 m`).
   - Fix: blend `g1` with a second **rotated, incommensurate-scale** sample of `tex_grunge`:
     ```wgsl
     let rot = mat2x2<f32>(0.8, -0.6, 0.6, 0.8);
     let uv2 = (rot * uv) * (GRUNGE_MACRO_SCALE * 0.37) + vec2f(0.37, 0.71);
     let dx2 = (rot * dx) * (GRUNGE_MACRO_SCALE * 0.37);
     let dy2 = (rot * dy) * (GRUNGE_MACRO_SCALE * 0.37);
     let g1b = textureSampleGrad(tex_grunge, mat_samp, uv2, dx2, dy2);
     let g1m = 0.55 * g1 + 0.45 * g1b;
     ```
     Use `g1m` for `tone`! Because `0.37` is non-harmonic with `1.0` and rotated ~37°, the periodic checkerboard disappears completely at every altitude with negligible GPU cost (< 0.05 ms). Keep all existing `nocturne_render` tests passing!
2. **Eliminate the parallel 4 m beach/hill stripes visible in `coast.png` and `forest.png` (`tools/lab/src/terrainscene.rs`):**
   - In `terrain_pbr_texture`: remove the low-frequency `broad` luminance wave from **albedo** so albedo carries only fine high-frequency isotropic sand/rock grit (`0.91..1.00`, variance `< 0.09`), keeping `broad` subtle in the normal/roughness channels only; also switch `desc.uv_scale` from `0.25` to `0.125` (`8 m` tile, still evenly dividing `256 m` origin shifts!) so close-up slopes show crisp fine grain with zero repeating stripes.
3. **Eliminate the ruler-straight Forest↔Desert biome line visible in `overview.png` (`engine/crates/nocturne_terrain/src/field.rs`):**
   - When evaluating `RegionShape::HalfPlane` / `Box` / `Circle` biome weights (for `BiomeRegion`s, NOT `FlatPadSpec`s so the Proving Ground stays a crisp flat pad!), domain-warp `(x, z)` using a gentle low-frequency 2-octave `warp2` (amplitude `~210 m`, freq `1/900`, seeded from `config.seed`) so biome boundaries wind naturally across hills and valleys instead of forming straight N–S / E–W lines!
   - Keep all 35 `nocturne_terrain` unit tests passing (check Proving Ground flatness, biome coverage areas, and second-world volcanic island test!).

## Files you own

- `engine/crates/nocturne_render/src/shaders/material_textures.wgsl`
- `tools/lab/src/terrainscene.rs`
- `engine/crates/nocturne_terrain/src/{field,blueprint}.rs`
- Do NOT edit any `Cargo.toml`, `kestrel*`, or run `git commit/reset/checkout/stash`.

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_terrain` passes (all 35+ tests, 0 failures, 0 warnings).
A2. `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo test --release -p nocturne_render` passes (0 failures).
A3. Re-capture all 8 views under GPU flock:
    `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --capture mountains,forest,river_lake,coast,desert_oasis,grassland,proving_ground,overview --out /data/kestrel-scratch/w5-terrain/review4 --size 1280x800 --time-of-day 10`
    exits 0 with 0 wgpu errors.
A4. Re-run 1920×1200 pipelined streaming bench under GPU flock:
    `flock /home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d/target/gpu.lock nice -n 10 cargo run --release -p nocturne_lab -- --scene terrain --bench --seconds 4 --size 1920x1200 --drs off --pipelined`
    exits 0 with `avg_fps >= 60.0` and `p99 < 16.7 ms` (or report exact numbers).
A5. `nice -n 10 python3 -I tools/check_docs.py` exits 0.

## Finishing

Do NOT run `git commit` or `git push`. Report exact files changed, test counts, capture paths, and benchmark JSON summary.
