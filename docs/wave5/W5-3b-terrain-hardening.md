# W5-3b: Harden `nocturne_terrain` against Blueprint Bin guides (erosion, cavity AO, zero-hole hysteresis streaming)

Read these files FIRST (do NOT skip the Blueprint Bin guides!):
1. `AGENTS.md` and `docs/WAVE5.md`
2. Blueprint Bin guides (MANDATORY — summarize what you applied and every deviation in `docs/guide-notes/wave5-terrain.md`):
   - `/data/blueprintbin/library/guides/big-terrain/planet-terrain/planet-terrain--hoimar-planet-generator.md`
   - `/data/blueprintbin/library/guides/big-terrain/terrain-generation-erosion/terrain-generation-erosion--seblague-hydraulic-erosion.md`
   - `/data/blueprintbin/library/guides/big-terrain/terrain-lod/terrain-lod--reanschwarzer1-somniumengine.md`
3. Existing code in `engine/crates/nocturne_terrain/src/{coords,biomes,roads,field,mesh,stream,lib}.rs`
4. `engine/crates/nocturne_render/src/shaders/material_textures.wgsl` lines 245–320 (to see how `vcol.rgb` and `vcol.a` are actually shaded!)

Workspace root `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (shared workspace; sibling agent W5-3c is concurrently editing `nocturne_render` and `tools/lab` — do NOT touch anything outside your ownership!).

## Files you own

- `engine/crates/nocturne_terrain/src/{biomes,field,mesh,stream,lib}.rs` and `engine/crates/nocturne_terrain/README.md`
- NEW: `docs/guide-notes/wave5-terrain.md`
- Do NOT touch `Cargo.toml`, `engine/crates/nocturne_terrain/Cargo.toml`, `nocturne_render`, `tools/lab`, or any other crate. Do NOT run `git commit/reset/checkout/stash`.

## Review findings to fix (all 5 are required)

1. **CRITICAL SHADER FIX — `vcol.a` MUST be baked cavity AO, NOT moisture (`mesh.rs`)!**
   - In `nocturne_render/src/shaders/material_textures.wgsl:315`, `o.ao = l.orm.r * vcol.a`.
   - Currently `mesh.rs:58` writes `sample.moisture` into `vcol.a`, which makes dry desert terrain (`moisture ~ 0.1`) almost black in ambient light!
   - Fix: compute **baked cavity AO** in `[0.60, 1.0]` from the 1-ring halo height curvature `(h - 0.25 * (hx0 + hx1 + hz0 + hz1)) / cell_f32`: flat ground and ridges get `~1.0`, concave valleys and erosion gullies darken smoothly down to `~0.60`–`0.75`!
   - Also check `vertex_color`: `nocturne_render` multiplies `vcol.rgb` in **linear** light (unorm8), so ensure `BiomeKind::tint()` and road/dirt/snow colours are well-balanced grounded linear albedos (not oversaturated plastic; snow ~`0.78`, asphalt ~`0.05–0.07`, desert sand ~`0.42, 0.31, 0.18`, forest floor ~`0.10, 0.14, 0.07`, grassland ~`0.14, 0.22, 0.08`, mountain slate rock ~`0.18, 0.17, 0.16`, wet shore darkened slightly).
   - Also check **adaptive skirt depth** in `mesh.rs`: steep mountain cliffs at LOD 2–4 need `skirt_depth = (2.5 * cell_f32).max(4.0)` (or larger where edge slope is steep) so adjacent LOD rings NEVER show sky cracks on cliffs!

2. **Blueprint Bin `terrain-generation-erosion` (`SebLague`) macro hydraulic erosion (`field.rs`)**:
   - Follow the guide's exact rule: *"Erode in terrain units and bake the resulting heights before roads, collision and foliage are generated."*
   - In `WorldTerrain::new(config)`: add an optional field `pub enable_erosion: bool` (default `true`) on `TerrainConfig` (keep `Default` and existing struct fields backward-compatible; also provide `TerrainConfig::default()`).
   - Pre-bake a deterministic seeded coarse macro erosion delta grid (e.g., `257 × 257` covering `[-2560, +2560]` -> `20 m` cell spacing, `35_000` seeded droplets using `nocturne_core::Rng` and the guide's radius-3 brush, inertia `0.05`, capacity `max(-4 * delta * speed * water, 0.01)`, `deposit = 0.3`, `erode = 0.3`, `evaporate = 0.99`, max `30` steps, clamping removal to available drop, with corrected downhill speed acceleration `sqrt(max(0.0, speed*speed - 4.0 * delta))` — document this deviation in `docs/guide-notes/wave5-terrain.md` as the guide instructs!).
   - Bake the erosion ONLY on the raw terrain macro heightfield (weighted strongest on Mountains & Forest hills, faded to 0 inside the Proving Ground, Oasis, and Coast sea floor), store the eroded macro delta (or eroded base grid) inside `WorldTerrain`, and sample it via **smooth bilinear/bicubic interpolation** inside `sample_height` BEFORE applying fine procedural micro-detail, river/lake carving, and road/proving-ground flattening!
   - Performance requirement: `WorldTerrain::new` with erosion enabled MUST finish in `< 350 ms` in release mode, and LOD 0 tile generation (`build_tile_mesh`) MUST remain `< 6 ms`!
   - Tile boundary seam invariance (`max_diff == 0.0`) and Proving Ground flatness (`20.0 ± 0.05 m`) MUST stay 100% intact!

3. **Blueprint Bin `planet-terrain` streaming guarantees (`stream.rs`)**:
   - **Generation tokens (`u64`)**: every job carries a monotonic `gen: u64`; per-tile `latest_gen` tracks the newest requested job so stale/cancelled completions are cleanly accounted for (`skipped_stale: u64` in `StreamStats`).
   - **Zero-hole interim acceptance**: when a worker finishes `(coord, lod)` for a tile that is currently **NOT cached** (and still within `unload_distance`), **ACCEPT it immediately** even if the camera has since moved closer and now wants a finer LOD — then immediately enqueue the finer LOD! Never drop a completed tile and leave a visible hole in the ground during fast flight!
   - **Coarsening on retreat + LOD hysteresis**:
     - Add `pub hysteresis_m: f64` to `StreamConfig` (default `24.0`).
     - A cached tile at `c.lod` refines to a finer LOD (`new_lod < c.lod`) when `dist <= lod_distances[new_lod] - hysteresis_m`, and **coarsens** to a coarser LOD (`new_lod > c.lod`) when `dist >= lod_distances[c.lod] + hysteresis_m`!
     - Keep the currently cached tile visible while its replacement (finer OR coarser) generates on a worker thread; swap atomically only when the replacement arrives in `StreamStep.ready_tiles`!
   - **Backward compatibility**: keep every existing public type/method (`WorldTerrain`, `TerrainConfig`, `TileMeshData`, `build_tile_mesh`, `TerrainStreamer::new`, `update`, `stats`, `config`, `StreamStep`, `StreamStats`, `StreamConfig`) working seamlessly so sibling agent W5-3c compiles against `nocturne_terrain` without breakage! (Keep all existing fields on `StreamConfig`, `StreamStats`, `StreamStep`, `TerrainConfig`, `TileMeshData`.)

4. **Helper for GPU consumers (`field.rs` / `biomes.rs`)**:
   - Expose `pub fn water_bodies(&self) -> Vec<TerrainWaterBody>` (or similar clean helper returning the sea/coast, lake, and oasis water planes with `(center_world: WorldPos, half_extent: [f32; 2], surface_y: f32, depth: f32)`) so any renderer/scene can place matching water volumes without hardcoding coordinates! (Keep existing API intact; this is purely additive.)

5. **Write `docs/guide-notes/wave5-terrain.md`**:
   - Concise engineering note citing the 3 Blueprint Bin guides you read (`planet-terrain--hoimar-planet-generator`, `terrain-generation-erosion--seblague-hydraulic-erosion`, `terrain-lod--reanschwarzer1-somniumengine`), listing what we adopted, what we deviated from (and why, e.g. downhill speed sign in erosion, flat 5×5 km tiled grid instead of cube-sphere, vertex cavity AO + triplanar now vs full clipmap stack in next step), and the measured timings.

## Acceptance criteria (all must pass)

A1. `nice -n 10 cargo test --release -p nocturne_terrain` passes with **at least 26 unit tests** (all 21 existing tests + at least 5 new tests):
    - **Cavity AO test**: desert flat ground has `vcol[3] >= 0.90` (NOT dark!), while concave mountain valleys/gullies have lower AO than adjacent ridges (`ridge_ao > valley_ao`).
    - **Erosion determinism & effect test**: two `WorldTerrain::new` with same seed produce bit-identical eroded grids; mountain region shows non-zero erosion delta (RMS delta `> 0.3 m`), proving ground stays flat (`20.0 ± 0.05 m`), and `WorldTerrain::new` takes `< 500 ms` (target `< 350 ms`).
    - **Zero-hole interim acceptance test**: request a tile while flying fast toward it so target LOD changes mid-flight; verify the streamer accepts the coarser tile first (zero holes!) and then upgrades it to the finer LOD without ever dropping the tile.
    - **Coarsening + hysteresis test**: load a tile at LOD 0 near focus, retreat smoothly beyond `lod_distances[0] + hysteresis_m`, verify it downgrades to a coarser LOD; oscillate within `±hysteresis_m * 0.5` around `lod_distances[0]` and verify **zero** job churn!
    - **Stale generation token test**: retreat beyond `unload_distance` while jobs are in flight and verify stale completions are discarded and never re-insert evicted tiles.
A2. Measured release timings printed in test output: `WorldTerrain::new` ms (with erosion) and LOD 0 tile gen ms (`< 6 ms`).
A3. `nice -n 10 cargo build --release -p nocturne_terrain` succeeds with **0 warnings**.
A4. `nice -n 10 python3 -I tools/check_docs.py` exits 0 (`check_docs: ok`).
A5. `docs/guide-notes/wave5-terrain.md` exists and cites all 3 Blueprint Bin guides.

## Finishing

Do NOT run `git commit` or `git push`. Report files changed, exact test counts, measured timings (`WorldTerrain::new` ms and LOD 0 ms), and A1–A5 outputs.
