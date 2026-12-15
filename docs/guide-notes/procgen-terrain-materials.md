# Guide notes: terrain + materials (kiln_procgen noise / terrain / texgen / scatter)

## noise-generation--auburn-fastnoiselite (generate-levels/noise-generation/noise-generation--auburn-fastnoiselite.md)
- Used for: `noise.rs` `noise2` / `noise3` (simplex-family gradient noise).
- Adopted: skew/unskew constants F=(sqrt3-1)/2, G=(3-sqrt3)/6; three-corner 2D scan with (R^2-d^2)^4 compact weights and R^2=0.5; unit-circle gradient table at 7.5 degree offsets (32 entries, not 24x5+8); output scale 99.83685446 (verified: range ~[-1,1]); 3D uses R^2=0.6 and a calibrated scale of 32; hash-then-mask gradient selection. Its "mean ~0, no axis artefact" tests became `noise::tests`.
- Not used / wrong / missing: the 3D two-offset-grid (BCC) scan and 16-sample brute-force scanner were skipped; classic 4-corner simplex is cheaper and I needed speed for texgen. The hash primes/multiplier were replaced by my own integer mixer. The guide is mostly prose about which upstream branches are omitted ("not a reconstruction"), which is honest but not actionable. No tileable/periodic variant is covered at all (the guide says "performs no explicit tiling"), and tiling is what texgen needs most, so I wrote periodic Perlin-style lattice noise (`pnoise2/3`, `pfbm2`, `pworley2`) from my own knowledge.
- Helpfulness: 3 (decent orientation; gave exact constants I would otherwise have recalled less precisely).
- Counterfactual: I would have written classic Gustavson simplex with gradients of length sqrt2 and scale 70; result nearly the same.

## noise-generation--auburn-fastnoiselite--progressive-and-independent-warping (generate-levels/noise-generation/...progressive-and-independent-warping.md)
- Used for: `noise::warp2` with `WarpMode::{Progressive, Independent}`; used in terrain dune warp.
- Adopted: the key distinction (progressive looks up the already displaced position at each octave, independent always uses the original position); amplitude normalised by the geometric series of gains so total displacement is bounded; two decorrelated vector channels.
- Not used / wrong / missing: the C-vs-C++ floor/round quirks, the gradient-record output tables and the 3D transform were irrelevant. Its default amplitude (30 vs 1 between C and C++) is a reminder, not guidance.
- Helpfulness: 2 (the progressive/independent loop split is a 5-line idea I already knew once named).
- Counterfactual: I would have done a single-pass warp; I now have both modes and a test that checks they differ.

## terrain-generation-erosion--seblague-hydraulic-erosion (big-terrain/terrain-generation-erosion/...seblague-hydraulic-erosion.md)
- Used for: `terrain::erode` (droplet erosion), plus sediment and flow maps in `generate_terrain`.
- Adopted: droplet state (water, speed, sediment, direction), inertia 0.05 blend of previous direction and -gradient, bilinear height/gradient, capacity = max(-dh*speed*water*k, min), deposit to the four old-cell corners using bilinear weights, erosion through a radius-3 normalised linear-falloff brush limited by the drop, 0.3 deposit/erode rates, 0.99-ish evaporation (I use 0.988), border margin = brush radius + 2, serial deterministic baseline. Acceptance case numbers (capacity 0.4 for drop 0.1) were sanity checks.
- Not used / wrong / missing: the guide itself flags that the reference's speed update `sqrt(speed^2 + dh*g)` SLOWS droplets downhill; I used the physical sign (accelerate downhill, clamp speed to 3). Lifetime 30 steps is tuned for the reference's unit-height terrain; at metres and 1 m cells I used 60. I added what the guide does not cover but my terrain needed: a per-cell hardness mask (cliff strata barely erode, scree erodes easily), deposit of leftover sediment where a droplet dies, a flow-count map, and net-height-change as the sediment map. Without hardness, 120k droplets shredded the terraced cliffs into spikes.
- Helpfulness: 4 (short, correct and directly implementable; the sign caveat saved debugging time).
- Counterfactual: I know this algorithm; I would have copied the original speed sign and likely shipped over-eroded cliffs for longer.

## procedural-scatter--hungryproton-scatter (vegetation/procedural-scatter/procedural-scatter--hungryproton-scatter.md)
- Used for: `scatter::poisson_disc` and `relax`.
- Adopted: active list + background grid, annulus r..2r candidates, retire a centre after its attempt budget, snapshot-based relaxation with decaying step (0.01 * 0.5^k), "validate or revert" caution. Its flagged bugs (grid stride aliasing, start point not emitted, single start missing islands) shaped my choices: x-fast strides, emit the start point, random restarts for disconnected islands, a dynamic search window because the radius varies.
- Not used / wrong / missing: the guide is about uniform radius and 3D volumes with GPU relax; variable radius (my main requirement), exclusion zones, cluster scattering and terrain-rule density are not covered. 15 attempts default vs my 30.
- Helpfulness: 3 (good bug warnings, nothing on the variable-radius part).
- Counterfactual: plain Bridson from memory; I would have hit the island problem later.

## node-graph-materials--rodzill4-material-maker (editors-tools/node-graph-materials/...rodzill4-material-maker.md)
- Used for: framing only; `texgen/kit.rs` is "generators -> filters -> combiners over float fields with a final output node".
- Adopted: vocabulary and the idea that every node works in tileable UV space. Nothing else.
- Not used / wrong / missing: the guide is entirely about compiling a node graph into GLSL (template substitution, scope-keyed deduplication of declarations). That is a shader-codegen compiler; I evaluate eagerly on CPU. It contains no recipes (bricks, cracks, rust, edge wear, curvature, normal-from-height) which is what the task needed.
- Helpfulness: 1 (misleading title for my purpose; confirmed the mental model I already had).
- Counterfactual: identical result. A guide on texture recipes (curvature-based edge wear, cavity dirt, layered strata) would have been valuable.

## world-map-generation--libtcod-libtcod (generate-levels/world-map-generation/world-map-generation--libtcod-libtcod.md) [skimmed]
- Used for: nothing directly. Read the mechanism (rain-shadow sweeps, erosion that cuts a path repeatedly, a separate mudslide pass that reads one snapshot and writes another).
- Adopted: the mudslide snapshot idea informed the slope-limited smoothing pass (`smooth_walkable` reads a snapshot, writes the result). Scree (talus at the foot of cliffs, `scree_fill`) is my own angle-of-repose dilation.
- Not used / wrong / missing: coast/biome/river logic does not apply to a mesa basin.
- Helpfulness: 1.
- Counterfactual: same.

## terrain-lod--reanschwarzer1-somniumengine (big-terrain/terrain-lod/terrain-lod--reanschwarzer1-somniumengine.md) [skimmed]
- Used for: nothing in code; it is about cached material clipmaps (1024^2 pages, density halving per level), not geometry LOD or splat blending.
- Adopted: only the reminder to keep material data separate from displacement/collision. My terrain LOD is geometric (stride 1/2/4 with skirts) from my own design.
- Not used / wrong / missing: no terrain-material blending detail despite the brief's hint; no stitching/skirt guidance.
- Helpfulness: 1.
- Counterfactual: same.

## Needed but not covered by any guide
Tileable noise and cellular patterns; procedural PBR recipes (strata, concrete formwork, corrugation, chipped paint, rust runs, tread, weave); height-to-normal and cavity AO; terrain shaping (terraced cliffs, scree by repose-angle dilation, pad flattening with smooth blend, LOD stitching and skirts); variable-radius Poisson with exclusions and clusters.
