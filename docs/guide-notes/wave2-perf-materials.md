# Wave 2 engineer A: foundation performance + material shading (progress notes)

(Running notes, newest last. The final guide-notes sections "Blueprint Bin guides" and "External references" are at the bottom.)

## 0. Audit of the previous engineer's work (14 Dec, resumed 15:50)
- `bcn.rs` (1,220 lines): BC4 / BC5 / BC7-mode-6 encoders, reference decoders, linear-light mip chains, content-hash disk cache
  (`target/kiln_cache/<hash>.kbc`, key = map kind + size + ENCODER_VERSION + all source texels), 12 unit tests. FINISHED and tested.
- `resources.rs`: BC7 sRGB albedo, BC5 normal (xy, z rebuilt in `unpack_normal`), BC7 linear ORM+height; plain RGBA8 fallback when
  `Gpu::bc_textures` is false (`KILN_NO_BC=1` forces it), arrays allocated at the reserved size and grown by GPU copy, `TextureStats`
  (VRAM, cache hits, encode seconds). FINISHED; shader shares one layout for both paths.
- `kiln_lab --bc-report` exists (PSNR / angular error per material, encode timing, cache check).
- Not yet done by them: measurement of forward time before/after, close-up visual check, height_scale wiring, everything in goals 2 to 6.
- Measured at audit (1024 px, 31 materials, 3 threads, cold cache): encode 6.7 s total (0.215 s per material, 93 maps with mips);
  warm cache 0.11 s (93 hits). BC7 albedo PSNR min 47.9 / mean 53.0 dB; ORM+height min 31.4 (canvas AO) / mean 45 to 52 dB;
  BC5 normals mean 0.36 deg angular error (p99 up to 4.7 deg on rock, max 25 deg on the noisiest rock/dirt texels). 16.78 -> 4.19 MB per material (x4.00).

## 1. Measurement method (added 15:55)
Separate bench runs differ by up to +-30 % (GPU clocks, the user's desktop, other agents' GPU runs); `sky_fog`, `taa` and `gtao` moved
between runs although nothing about them changed. Added `kiln_lab --bench --ab key=value`: the bench alternates between base settings (A)
and base + overrides (B) every 12 frames on the same route and prints one JSON line per arm, so drift cancels. All numbers below
marked "A/B" are from that mode (8 s, 1920x1200, High, tex 512, load average 3 to 6 from other agents). Other new lab knobs:
`--set minpx= detail= ablate= hex= macro= dust= skirt= debug= shadows=`. `FrameStats::triangles_main_view` = triangles of one camera pass.

## 2. Done: POM diet, LOD by screen-space error, small-instance cull (15:56)
- `material_textures.wgsl`: POM taps are `textureSampleLevel` at ONE mip level computed up front from the uv footprint (geometric mean of
  the axes, +0.5 bias); step count 4..12 from the march length in texels (3 texels per step) so far/steep-facing pixels take 4; one bisection
  step + secant interpolation for the hit; terrain blend-height pass no longer runs POM (it used to run POM twice per layer per plane);
  layers under ~10 % blend weight skip POM. A/B: POM quality 2 vs 0 costs 0.5 ms (was about 1.4 ms in the first single-run ablation).
- `lod.rs` (new): measured object-space LOD error (two-sided 95th percentile surface distance via uniform grid + exact
  point-triangle distance), stored per level in `MeshRecord::lod_error`. `culling.rs::pick_lod`: level k allowed when
  `err_k * scale / dist * (H_out / 2 tan(fov/2)) <= LOD_TAU_PX / lod_bias` pixels; hysteresis (coarser below 0.85 tau, finer again above
  1.1 tau) from a per-view table; viewport height is the OUTPUT height so render scale / DRS do not move LODs. Replaces the fixed
  radius fractions [0.20, 0.07, 0.025], which kept the full mesh until the bounding sphere was under 20 % of the screen height.
- `RenderSettings::min_instance_px` (High 1.5, Low 3, Medium 2, Ultra 1.0): instances whose bounding sphere projects under that radius
  are not drawn (pebbles: 3,750 instances of 80 to 320 triangles).
- A/B, High: LOD+minpx on vs off: main-view triangles 1.28 M -> 0.77 M (route average), all passes 4.83 M -> 2.89 M;
  forward 6.28 -> 5.68, prepass 1.61 -> 1.17, shadows 2.24 -> 1.56 ms (GPU total 14.8 -> 13.1 ms). minpx alone: 3.18 M -> 2.89 M tris.
- Where forward time goes (A/B, 5.9 ms): no texture fetches at all 3.1 ms (so material fetch = 2.8 ms); albedo fetch about 0.8, ORM 0.25,
  normal about 0, POM 0.5, terrain 3rd layer / blend pass 0.5, detail layer 0 (fades by 28 m); lights 64 -> 0 = 0.5; anisotropy 16 -> 1 = 0
  (so the Intel "no aniso on sRGB" advice is not worth a code change here); gradient vs explicit-LOD fetch = 0.

## 3. Done: texture compression verification, height_scale, world overlays, terrain LOD fix (16:45)
- Formats confirmed in code and on the GPU: albedo `Bc7RgbaUnormSrgb`, normal `Bc5RgUnorm` (z rebuilt in `unpack_normal`, clamped at 0), ORM+height `Bc7RgbaUnorm`
  (height stays in alpha: one fetch for AO, roughness, metallic and height; a separate BC4 height map was not built, see section 5). RGBA8 fallback verified with
  `KILN_NO_BC=1` (same shader, `Gpu::bc_textures` false path); mip chains are linear-light and renormalised (unit tests: mean colour constant across mips within 1 %,
  normals unit length); the disk cache key includes the map kind, size, `ENCODER_VERSION` and every source texel (test: one flipped bit changes the key);
  added `prune_cache` (oldest first, `KILN_CACHE_MAX_MB`, default 1 GB; the dir had grown to 239 MB of dead keys) and a four-channel ORM PSNR test; the thresholds are now
  documented against the measured `--bc-report` table.
- Encode time, 31 materials at 1024, 3 threads (`KILN_MAX_THREADS=3`): cold cache 6.7 s (0.215 s per material, 93 maps); warm cache 0.11 s; per 1024 map single thread:
  BC7 albedo 108 ms, BC5 37 ms, BC7 ORM 116 ms. Level creation at 512 with warm cache: `create_material` total 0.06 s.
- VRAM (printed by the lab at load): 512 px: 268 MB (old fixed allocation) -> 41.9 MB (x6.4; the same 40 layers as RGBA8 would be 168 MB = x4.0). 1024 px: 805 MB -> 167.8 MB (x4.8);
  plain RGBA8 at 1024 with the new right-sized arrays: 671 MB.
- Forward time, compressed vs plain (best of 2, normalised by the fixed-cost `sky_fog` pass because of clock drift): 512: 4.55 / 5.24 ms (BC / RGBA8), 1024: 4.54 to 4.91 / 5.01 to 5.30 ms.
  Honest reading: BC is at best 0 to 8 % faster and well inside the noise; the brief's predicted 1 to 2.5 ms did NOT appear. 1024 costs the same as 512 once compressed. The win is VRAM (4 to 6.4x) and
  load time, not frame time. Captures at 1920x1200: BC vs RGBA8 at 1024 PSNR 44.5 to 47.5 dB, 3x nearest-neighbour crops of corrugated paint, sand ripples and slab show no blocking or banding.
- `kiln_lab/src/levelscene.rs::relief_depth_m(name)`: per-material parallax depth in metres, `height_scale = depth_m * uv_scale` (was 0.035 / 0.02 for everything = 10 cm concrete, 16 cm terrain sand);
  thin coatings (metals, plastics, shells, weapon, glass, emissive) get 0 and skip the march entirely. NOTE: the "suggested per-material height_scale values" the task mentioned are NOT in
  `wave2-materials.md` (searched the file, texgen/*.rs and the example); these values are renderer-side judgement, tune from close-ups.
- World overlays (`RenderSettings::material`, uniform `MK` + 256x256 grunge atlas generated in `resources::make_grunge`): macro tone variation on terrain and every triplanar material, dust on upward faces,
  dirt skirt on vertical faces within 0.4 m of the floor. First version used analytic 3D value noise (5 noise evaluations per pixel): 1.0 ms. Moving the noise into the atlas (2 fetches) brought it to 0.3 ms.
  Hex tiling evaluated and NOT enabled: it triples the albedo fetches on the ground (an albedo fetch is about 0.8 ms of the forward pass), and the slab and sand showed no visible tiling in
  the close-ups once the tone overlay was on. The knob `hex_tiling` is reserved.
- Terrain chunk LOD: the measured LOD error of every terrain chunk came out as exactly 1.5 m / 4.5 m (the 90th and 95th percentile landed on the hidden skirt vertices, 10 to 20 % of the vertices);
  switched to 1.5 x the 80th percentile (real values 0.03 to 0.3 m at stride 2). Main-view triangles at 1920x1200: aerial 1.36 M -> 1.10 M, overlook 1.29 M -> 1.00 M.

## 4. Final measurements (1920x1200, High, tex 512, A/B in one process, 8 s, other agents running)
| change (A = on, B = off) | main view tris | all passes tris | forward | prepass | shadows | GPU total |
|---|---|---|---|---|---|---|
| High: LOD by error + min instance size | 0.61 M vs 1.28 M | 2.32 M vs 4.83 M | 5.84 vs 6.87 | 1.22 vs 1.77 | 1.46 vs 2.46 | 14.7 vs 17.5 ms |
| Low: same | 0.42 M vs 1.28 M | 1.46 M vs 4.18 M | 4.09 vs 5.80 | 0.95 vs 1.71 | 0.72 vs 1.60 | 9.4 vs 12.6 ms |
| High: POM quality 2 vs off | same | same | 5.52 vs 5.19 | 1.16 vs 1.17 | | 14.1 vs 13.9 ms (POM = 0.33 ms; was about 1.4 ms) |
| Low: POM 2 vs off | | | 4.87 vs 4.54 | | | |
| High: macro + dust + skirt on vs off | | | 5.54 vs 5.31 | | | 0.23 ms |
Preset sweep (separate 4 s runs, drift +-1 ms): low 9.0 to 10.1 ms, medium 10.5 to 10.9, high 11.9 to 13.8, ultra 13.3 to 14.3 ms GPU (taa 1.1 to 1.5 ms and shadows are other owners' passes).
Geometry per named view (main camera, one pass, High): spawn 0.70 M, yard 0.66, toybox 0.71, bunkers 0.43, radar 0.26, containers 0.41, range 0.30, hangar 0.47, tanks 0.38, tower_ne 0.15, gate 0.17,
overlook 1.00, aerial 1.10, closeup 0.60 M (LOD off: 1.46, 1.38, 1.46, 0.83, 0.45, 0.60, 0.51, 0.76, 0.59, 0.24, 0.23, 2.88, 2.90, 1.02 M). Route average 0.61 M.
Target "forward + prepass <= 3.5 ms" is NOT met: forward 5.5 + prepass 1.2 = 6.7 ms at 1920x1200 on this loaded machine (the orchestrator's 4.3 + 1.3 was a lighter moment or route).
Where it goes (forward 5.8 ms, A/B ablations): 3.1 ms with all material fetches removed (vertex + raster + lighting hooks: sun shadow, clusters, ambient, AO), 2.8 ms material fetches
(albedo 0.8, ORM 0.25, normals about 0, terrain 3rd layer 0.5, POM 0.3 to 0.5), the rest ALU. Forward is pixel-bound (render scale 0.7 halves it), so the remaining lever is dynamic resolution, and the lighting hooks.
Popping: along a 36-frame route fly-through the consecutive-frame PSNR series with LOD on and off differ by at most 1 dB per frame; runs are byte-deterministic.

## 5. Evaluated and not done (with reasons)
- Per-map sampler policy / no anisotropy on sRGB (Intel guidance): anisotropy 16 vs 1 = 0.0 +- 0.15 ms in the A/B; gradient (`textureSampleGrad`) vs explicit-LOD fetches = 0.0; kept 16x everywhere.
- Slimmer prepass, vertex quantisation, index-buffer optimisation: prepass is 1.2 ms for 0.61 M triangles; from the LOD A/B the geometry-attributable part is about 0.8 ms per M triangles = 0.5 ms,
  so at most 0.2 to 0.3 ms is on the table. Not worth the vertex-format change across all passes while other owners edit shaders that read the vertex layout.
- Dithered LOD cross-fade: transitions happen at <= 1.1 px of geometric error and the route PSNR shows no pop signature; not needed.
- Separate BC4 height texture: the POM march is now 4 to 12 explicit-LOD fetches and costs 0.3 ms in total; the extra bindings and cache streams would not move that.
- BC1 albedo (half the bytes): compression showed no forward-time change, so halving albedo bytes again is not expected to.

## 6. Files changed this session (resumed engineer A)
Mine: `kiln_render/src/{culling.rs, resources.rs, settings.rs, renderer.rs, layouts.rs, bcn.rs, lib.rs}`, new `kiln_render/src/lod.rs`, `shaders/material_textures.wgsl`,
`kiln_render/README.md`, `kiln_lab/src/{cli.rs, levelscene.rs, scene.rs}`, `kiln_lab/src/modes/{bench.rs, capture.rs}`. Shared-file edits (all additive): `settings.rs` (`min_instance_px`, `MaterialSettings`),
`renderer.rs` (frame-start plumbing: `cull.view_px_height / min_instance_px / main_lod_bias`, `materials.set_knobs`, `FrameStats::{triangles_main_view, lod_switches}`, `set_ground_level`, `texture_size_px`),
`lib.rs` (`pub mod lod`, `MaterialSettings` re-export), `cli.rs` (`--ab`, `--set minpx|shadows|detail|ablate|hex|macro|dust|skirt|skirth|debug`; another owner edited the same file concurrently, the edits merged).
Not touched: shadows.rs, clusters.rs, lighting files, forward.wgsl (`LIGHT_FRAG = in.pos;` and `* G.exposure.x` are intact; the forward shader needed no edit, overlays live in `eval_material`).
Behaviour change for the lighting owner: `cull_sort_batch` shadow views (`require` contains CAST_SHADOW) now use `max(view.lod_bias, camera lod_bias)`, i.e. the camera's error tolerance, instead of the
0.7 / 0.35 scaling; coarser caster LODs produced lit patches on LOD'd concrete barriers. `CullView` is unchanged, so `passes/shadows.rs` compiles as is.

## Blueprint Bin guides

### mesh-lod-virtual-geometry--zeux-niagara (/data/blueprintbin/library/guides/run-fast/mesh-lod-virtual-geometry/...zeux-niagara.md)
- Used for: `culling.rs::pick_lod` and `lod.rs`: per-level object-space error, selection by projected error `error * scale / distance <= threshold`, `lodTarget = 2p / (H * |P11|)` for p = 1 px, "strictly below
  the threshold", error in the same units as the transform, "visible popping near a cutoff is consistent with discrete selection without hysteresis" (hence the 0.85 / 1.1 band).
- Adopted: the selection formula and pixel conversion, scale-by-largest-axis, the idea of keeping errors non-decreasing along the chain, a worked acceptance case turned into the `lod_selection_by_screen_space_error` test.
- Not used / wrong / missing: meshlet packing and the simplifier error recurrence (we do not simplify at runtime; our generators give bare meshes, so I measure the error instead, which the guide does not cover),
  mesh shaders. It does not say how to get errors for meshes that arrive without them, which was the actual hard part, nor how skirts or merged groups distort a measured error.
- Helpfulness: 3
- Counterfactual: I knew the pixel-error formula; I would probably have kept the old size-fraction thresholds and tuned them per mesh by eye. The guide's explicit error-vs-distance framing pushed me to measure real errors.

### mesh-lod-virtual-geometry--mrdoob-three-js (same folder)
- Used for: confirming the threshold convention (`error * scale * P / D <= pixel threshold`, proposed 2 px) and "LOD flicker suggests a threshold crossing; log projected error before adding hysteresis or crossfade"
  (I log LOD switches per frame in the bench: `lod_switches_avg/max`, mostly newly visible instances).
- Adopted: threshold style, the logging advice. Not used: GPU culling, cluster queues, occlusion path, padded 64-triangle clusters.
- Not used / wrong / missing: nothing about hysteresis constants or shadow views; the audit marks 2 claims unsupported, in the parts I did not need.
- Helpfulness: 2 (a second statement of what Niagara already said, plus the log-first advice).
- Counterfactual: same code.

### mesh-lod-virtual-geometry--bevyengine-bevy (same folder; read the first half only)
- Used for: nothing. Border-locked meshlet hierarchy with METIS partitions; its selection heuristic `f * e * s / (z - r)` (distance minus radius) is the same family as the other two.
- Helpfulness: 1 for this task (a meshlet builder is not what a CPU-driven renderer with pre-made LOD meshes needs).
- Counterfactual: identical.

### multi-draw-batching--mrdoob-three-js (run-fast/multi-draw-batching/...)
- Used for: nothing new this wave (the shared mesh pool and per-geometry bounds came from it in wave 1; I re-read the intro to check the batch/instance contract still matched). Helpfulness: 1 this wave (2 in wave 1).

### adaptive-render-quality--starknightt-firefly-jar (run-fast/adaptive-render-quality/...)
- Used for: method only. "Separate pixel cost from simulation cost before lowering visual quality", "a frame cap hides headroom", compare windows on an identical camera path. It shaped the A/B bench (alternate settings on
  the same route, GPU pass times, discard warm-up) but contains no mechanism I implemented: it is a governor acceptance test for a browser, and DRS is another owner's.
- Helpfulness: 1. Counterfactual: I would have written the same A/B mode once the +-30 % run-to-run drift showed up.

### terrain-lod--reanschwarzer1-somniumengine (big-terrain/terrain-lod/...)
- Used for: nothing. The title promises terrain LOD, the content is a CLIPMAP OF CACHED TERRAIN MATERIAL (nested 1024^2 pages, update strips, 12 levels). Our terrain LOD problem was the mesh chunk levels and
  their selection; the guide says nothing about geometry LOD, skirts or seams. The one transferable idea (cache expensive material blending near the viewer) is not needed at our measured costs.
- Helpfulness: 0 for this task (misleading title; useful only to someone building a texture-space terrain material cache).
- Counterfactual: identical.

## External references

### docs/references/temporal-post-performance.md (sections 2, 3.7, 3.8, 3.9, 4)
- Used for: the POM recipe in 3.7 (explicit LOD computed once, steps 4 to 12 by angle and distance, one refinement step, fade by distance) is `material_textures.wgsl::parallax_uv`; the format table in 3.8.1 (BC5 normals, BC7 ORM, BC7 albedo)
  and the mip rules in 3.8.3 (linear-light albedo mips, renormalised normals, compress each level separately) match `bcn.rs`; 3.9's pixel-error formula and hysteresis (0.8 / 1.1) became `pick_lod`
  (0.85 / 1.1, OUTPUT height so DRS does not move LODs); section 4's step-zero ablation method (one resource per ablation) is how I found where forward time goes.
- Adopted: all of the above; the "triangle budget 0.6 to 1.0 M" target (route average 0.61 M, extremes 1.0 to 1.1 M).
- Not used / wrong / missing: several estimates did not hold on this GPU and say so themselves ("measure instead"): compression gave 0 ms of forward time, not 1 to 2.5; anisotropy on sRGB cost 0; `sample_d`
  at quarter rate cost 0 (explicit-LOD vs Grad A/B); POM saved about 1 ms, not 1 to 3. The `Unorm10_10_10_2` and masked-occlusion suggestions were not tried.
- Helpfulness: 4 (the structure, ablation discipline and the POM / LOD recipes were directly usable; the cost predictions were optimistic).
- Counterfactual: I would have done POM and LOD similarly from experience but probably skipped the hysteresis and not measured aniso/format effects separately.

### docs/references/materials-terrain-modelling.md (sections 2, 5, 6)
- Used for: 5.1/5.2 (cost table of de-tiling options, "macro modulation is almost free", hex tiling only for dominant ground layers) decided what to build and what to leave out; 5.4's variation stack
  (macro tone `lerp(0.82, 1.18)`, dust gated by up-facing x open x noise, base-of-object skirt) is `world_overlays`; 6.5 / 6.8 (terrain macro colour, rock skirts) are the terrain tone and the skirt; 4.x physical values guided
  the relief depths.
- Adopted: formulas and gates from 5.4 (re-tuned: tone amplitude, dust colour, skirt height), two-scale grunge sampled from a 4-channel atlas (the brief's grunge atlas), "keep an off tier".
- Not used / wrong / missing: the hex-tiling algorithm (5.3) was read and left out on measured cost; the baked 2048^2 terrain colour map (6.5) was replaced by analytic world noise (no bake step, no extra 4 MB fetch);
  the brief's `(1 - ao)` in the dust gate reads as "dust in cavities" under our AO convention (1 = open), I used `ao` (open areas); skirts need a height-above-terrain attribute that the vertex format does not carry, so I used a
  floor-height + radius approximation, which is only right on the flat compound.
- Helpfulness: 4. Counterfactual: I would have written a similar dust/macro shader from experience but would have started with hex tiling and discovered its cost late.
