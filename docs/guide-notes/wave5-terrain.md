# Wave 5 terrain hardening — Blueprint Bin guide notes (W5-3b)

Task: `docs/wave5/W5-3b-terrain-hardening.md`. This note records what we adopted from the three
Blueprint Bin guides, where we deliberately deviated, and the measured release timings.

## Guides read

1. `planet-terrain--hoimar-planet-generator` (Hoimar/Planet-Generator, GDScript, cube-sphere quadtree patches)
   — `/data/blueprintbin/library/guides/big-terrain/planet-terrain/planet-terrain--hoimar-planet-generator.md`
2. `terrain-generation-erosion--seblague-hydraulic-erosion` (SebLague/Hydraulic-Erosion, Unity, hydraulic erosion)
   — `/data/blueprintbin/library/guides/big-terrain/terrain-generation-erosion/terrain-generation-erosion--seblague-hydraulic-erosion.md`
3. `terrain-lod--reanschwarzer1-somniumengine` (ReanSchwarzer1/SomniumEngine, Rust, terrain material clipmaps)
   — `/data/blueprintbin/library/guides/big-terrain/terrain-lod/terrain-lod--reanschwarzer1-somniumengine.md`

## Adopted

### `planet-terrain--hoimar-planet-generator`

- **Generation tokens for cancellation safety.** Every streamer job carries a monotonic `gen: u64`;
  `TerrainStreamer` keeps per-tile `latest_gen` and discards superseded completions, counting them in
  `StreamStats::skipped_stale`. Completions for evicted/out-of-range tiles are never re-inserted.
- **Never swap visibility prematurely / keep parent visible while children prepare.** Cached tiles stay
  visible while their replacement (finer or coarser) generates on a worker; the swap happens atomically only
  when the replacement arrives in `StreamStep::ready_tiles`.
- **Zero-hole interim acceptance.** A completed tile for a currently uncached, still-in-range tile is accepted
  immediately even if the camera has since moved closer and now wants a finer LOD; the finer LOD is then
  queued so the tile upgrades without ever leaving a gap during fast flight.
- **Hysteresis for threshold oscillation.** The guide notes that a single strict LOD cutoff can oscillate and
  recommends tracing churn and adding hysteresis. We added `StreamConfig::hysteresis_m` (default `24.0 m`)
  with refine-at `lod_distances[new] - h` and coarsen-at `lod_distances[old] + h`.
- **Expanded halo for edge normals.** `mesh.rs` already samples a one-cell halo around each tile so edge
  normals are central differences matching the interior; we kept that contract and used the same halo for the
  1-ring cavity AO curvature.

### `terrain-generation-erosion--seblague-hydraulic-erosion`

- **Erode in terrain units and bake the heights before roads/collision/foliage.** `WorldTerrain::new` bakes a
  deterministic seeded macro erosion delta grid (`257 x 257`, 20 m cells over `[-2560, 2560]`, `35_000`
  droplets) and stores it in `WorldTerrain`; `sample_height` adds the bicubically interpolated delta to the
  raw macro height **before** fine micro-detail, lake/river carving, road carving and proving-ground
  flattening.
- **Droplet model parameters from the guide:** radius-3 normalized brush with weights proportional to
  `max(0, 1 - dist / radius)`, inertia `0.05`, capacity `max(-4 * delta * speed * water, 0.01)`,
  deposit `0.3`, erode `0.3`, evaporate `0.99`, max `30` steps, clamp requested erosion to `-delta` and each
  brush node's removal to its available height, credit only actual removal to sediment, bilinear deposit on
  climbs/over-capacity, and stop at the brush-safe border.
- **Seeded reproducibility.** Uses `nocturne_core::Rng` seeded from `TerrainConfig::seed`, so two
  `WorldTerrain::new` instances with the same seed produce bit-identical eroded grids.
- **Spatial weighting.** Erosion is strongest on Mountains and Forest hills (weight 1.0), weaker on Grassland
  (0.40) and Desert (0.12), and faded to zero inside the Proving Ground, oasis bank, compound apron, lake basin
  and coast sea floor.

### `terrain-lod--reanschwarzer1-somniumengine`

- **Sample a coarser ready level until its replacement is complete.** We keep the cached tile visible and
  deliver the replacement only when ready (`StreamStep::ready_tiles`), rather than dropping the old tile.
- **Coarsening on retreat.** Cached tiles coarsen back to cheaper LODs when the camera retreats past
  `lod_distances[old] + hysteresis_m`, avoiding an over-detailed stale cache.
- **Material caching belongs next to geometry LOD.** We did not port the nested 1024² clipmap stack yet
  (see deviations); the terrain shader already blends three triplanar layers in world space, so we hardened
  vertex colour/AO inputs first and left clipmap material pages as the follow-up step.

## Deviations and why

- **Reversed downhill speed sign in erosion.** The SebLague guide's compute shader uses
  `sqrt(max(0, speed^2 + 4 * delta))` where `delta = new - old` (negative downhill), which slows downhill
  motion; the guide explicitly says to reverse the sign to model gravitational acceleration and record the
  deviation. We use `sqrt(max(0, speed^2 - 4 * delta))` so downhill droplets accelerate. This is the only
  intentional algorithmic deviation in the droplet pass.
- **Flat 5 x 5 km tiled grid instead of cube-sphere quadtree patches.** Nocturne's test ground is a flat
  5 x 5 km world with 40 x 40 `128 m` tiles, not a planet. We took the streaming/cancellation/visibility ideas
  from the planet guide (generation tokens, atomic swap, interim coverage, hysteresis) and kept the existing
  `TileCoord` grid rather than porting cube-sphere projection and six-face quadtrees.
- **Coarse 20 m macro erosion grid, not full-resolution per-tile erosion.** Baking at 20 m and sampling
  bicubically (Catmull-Rom) keeps `WorldTerrain::new` well inside the `350 ms` budget and keeps LOD 0 tile
  generation under `6 ms`; high-frequency erosion channels are represented by the existing mountain crag /
  forest detail noise plus the eroded macro delta.
- **Baked cavity AO in vertex alpha instead of clipmap material pages.** `nocturne_render`'s terrain and
  material shaders already multiply AO by `vcol.a` (`o.ao = l.orm.r * vcol.a`). We replaced the accidental
  moisture-in-alpha with 1-ring halo curvature cavity AO in `[0.60, 1.0]` and adjusted vertex albedos to
  grounded linear values, so lit terrain is correct immediately. The full nested clipmap/detail material cache
  from the SomniumEngine guide is deferred to the next terrain-rendering step.
- **Adaptive skirt depth instead of exact edge stitching.** Skirts are at least `max(2.5 * cell, 4.0 m)` and
  deepen with the local edge slope (`+ 1.5 * |neighbour height difference|`), closing cliff cracks between
  LOD rings without changing triangle counts or requiring neighbour-aware stitching.
- **Zero-hole interim tiles also coarsen by hysteresis.** A coarser interim tile stays cached if the camera is
  still inside the refinement hysteresis band (`dist > lod_distances[target] - hysteresis_m`); this follows the
  guide's hysteresis advice and is documented in the streaming tests.

## Measured timings (release, single run, one core)

- `WorldTerrain::new` with erosion enabled: **~70–74 ms** (`69.60 ms` first run, `73.95 ms` second run;
  target `< 350 ms`, acceptance limit `< 500 ms`).
- Erosion mountain-region RMS delta: **11.56 m** over 10,000 grid nodes (acceptance `> 0.3 m`).
- LOD 0 tile generation (`build_tile_mesh`, 65 x 65 samples, 4481 verts / 8704 tris): **1.5–2.6 ms**
  (`1.86 ms` / `2.10 ms` on the mountain tile, worst `2.63 ms`; acceptance `< 6 ms`).
- `cargo test --release -p nocturne_terrain`: **27 passed, 0 failed** (21 existing + 6 new tests), ~1.1 s.
- Flat desert cavity AO: `1.000`; mountain tile ridge AO `1.000`, valley AO `0.600`.
- Zero-hole interim test: accepted LOD 4 first, then upgraded to LOD 0, never unloaded.
- Hysteresis oscillation: zero job churn over 24 updates around `lod_distances[0] ± hysteresis_m * 0.5`.
