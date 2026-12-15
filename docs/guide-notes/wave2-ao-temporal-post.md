# Wave 2: AO, temporal, post (engineer C): working notes

(Progress log first; the two guide-rating sections required by ARCHITECTURE.md section 9 are at the bottom and are filled in at the end.)

## Progress log

### 1. Audit of the previous engineer's work (resumed 14 Dec, ~15:50)
- FINISHED by predecessor and verified: `passes/gtao.rs`, `shaders/gtao.wgsl`, `shaders/gtao_hooks.wgsl`, `GTAO_VARIANTS`.
  Three compute dispatches (prefilter: view-depth pyramid 4 mips R32F at half res; main: half-res horizon integration with bent
  normals, Hilbert + R2 spatio-temporal noise; upsample: depth/plane-aware reconstruction to render res, Rgba8Unorm,
  rgb = world bent normal * 0.5 + 0.5, a = AO). Viewmodel (depth >= 0.9) and sky are excluded both ways (zero bent normal = "no data").
  forward.wgsl samples `.a`; ambient.wgsl calls `ao_bent_normal` / `ao_multibounce`; the stub texture is Rgba8Unorm (128,128,128,255).
  So format, binding and consumers already agree (checked by reading all four files).
- ALSO already present: `Tonemapper`, `Upscaler`, `PostSettings`, `dynamic_resolution/drs_*` fields in settings.rs, and the matching
  `--set` keys in kiln_lab cli.rs (ao, taa, bloom, bloomk, tonemap, vignette, grain, contrast, saturation, sharpen, upscaler, drs*).
- STILL STUBS at the start: `passes/taa.rs`, `passes/post.rs`, `shaders/post.wgsl` (ACES only). No `drs.rs`, no `taa.wgsl`, `bloom.wgsl`, `upscale.wgsl`.
- 61 lib tests pass.

### 2. AO verification + cost (done)
- Debug view now shows the raw AO value (`pow(ao, 2.2)` before the sRGB encode) so strength is judgeable (post.wgsl).
- Captures (toybox, containers, bunkers, closeup at 17.5 h): contact darkening at crate/barrel/container bases and under props, open ground
  near 1.0, weapon and sky exactly 1.0 (no halos, nothing cast onto the weapon). Single-frame noise is visible as a fine pattern on the
  open ground, intended to be integrated by TAA.
- Cost at 1920x1200 (GPU timestamps, best of the runs, loaded laptop):
  | | before | after (upsample 3x3, analytic ray, one exp2) |
  |---|---|---|
  | Low (1 slice x 3 steps) | 1.56 | 1.10 |
  | Medium (2 x 3) | 1.72 | 1.14 |
  | High (3 x 4) | 1.93 | 1.58 |
  Breakdown at Medium before the change (skip-one-dispatch ablation): upsample ~1.3 ms, main ~0.3, prefilter ~0.1-0.2.
  The upsample was ALU-bound (16 taps, two exp, a vector plane intersection per tap).

### 3. TAA (done, first version verified) ; ~16:30
- Files: `passes/taa.rs`, `shaders/taa.wgsl` (+ `shader.rs` FILES/VARIANTS, renderer.rs glue: `taa.reset()` in `reset_history`, `taa.skipped()`,
  post gets `taa.output_view()`). Halton(2,3) jitter len 8 (native) or ceil(8/s^2) <= 32 (temporal upscaler). Resolve = one compute dispatch per
  OUTPUT pixel: 3x3 Gaussian-weighted reconstruction of the jittered samples, nearest-depth (cross-5) velocity dilation, sky reprojected from
  camera rotation (`sky_reproj` matrix), Catmull-Rom 5-tap history fetch, luma-weighted YCoCg, variance clip (gamma 1.0, AABB intersection),
  count-in-alpha (N, cap 16) with alpha floor 0.08 rising to 0.4 with speed, history rescaled by `exposure.x/exposure.y`.
  History = own ping-pong Rgba16Float at display size (`Upscaler::Temporal`) or render size (`Spatial`): independent of dynamic resolution.
- Found by SEQUENCE test (8 frames, 4 deg/frame yaw, weapon in front): a faint ghost of the weapon edge on dark asphalt (colour clip cannot see
  dark-on-dark). Fix: the history alpha carries +0.5 when the pixel is the first-person layer; history that crosses layers is rejected.
- Static convergence: thin lattice/fence aliasing fully resolved; soft until the sharpen in post (below).
- Cost 1920x1200: 1.1 to 1.7 ms (noisy machine; budget 1.0). Bandwidth bound (~36 B/pixel of traffic): precomputing the 9 Gaussian weights on the CPU
  (native mode) and the 5-tap depth dilation did not change the time, so it is memory not ALU. Known: over budget by ~0.3 to 0.6 ms.
- kiln_lab (engineer A's crate), additive: `--converge N` (default 8 frames held still before the still so TAA settles; 1 = old behaviour),
  `--seq N --yaw DEG` (N consecutive frames with a yawing camera, written as `<view>_seq<k>.png`), `--set autoexp=1`.

### 4. Post chain (done, first version verified) ; ~17:00
- Files: `passes/post.rs`, `shaders/{post,bloom,meter,upscale}.wgsl`. Renderer glue: `record_bloom` under new scope `pass_names::BLOOM` ("bloom_meter"),
  `post.record(..., taa_out)`, `post.after_submit()`, `post.measured_log2_luminance()` feeds the exposure controller (the one-line edit), `post.reset_metering()`.
- Bloom: 6-level pyramid from half res, 13-tap bilinear downsample, Karis-weighted first level, input radiance capped at 80 (pre-exposed units), 3x3 tent
  upsample added with a 0.7 decay per level and normalised so the pyramid is an average of blurred copies; composite is an energy-preserving lerp (0.06).
  Without the cap a thousand-times-over emissive strip next to a moonlit weapon veiled the whole weapon; with it lamps glow and nothing hazes.
- Exposure metering: one 256-thread workgroup over bloom mip 3 (~120x75), centre-weighted log2 luminance, viewmodel excluded by depth, per-sample log clamped to
  [-14, 3]; result copied to a 3-slot MAP_READ ring and mapped after submit (no stall). Verified with the lighting owner's controller (auto exposure on, 40 frames):
  noon -2.26 -> -2.86 (key -3.12), night -4.37 -> -3.91: converging in the right direction at all three hours.
- Display transform: AgX (default, three.js-port constants; sRGB<->Rec.2020 derived from primaries and checked to invert), Khronos PBR Neutral, Hill ACES;
  RCAS-style sharpen in luma-compressed space, vignette in stops, contrast/saturation grade, monochrome luma-shaped grain, dither on the ENCODED value (so
  it is correct for both sRGB-format and plain targets).
- Spatial upscaler (`upscale.wgsl`): EASU-style 12-tap gradient-steered kernel in luma-compressed space, used when the scene is smaller than the output.
- Cost 1920x1200 (noisy): bloom+meter 0.6 to 0.75 ms, final pass 0.65 to 0.95 ms. Together ~1.4 ms: inside the 1.5 ms budget.

### 5. Grade defaults, upscaler comparison, dynamic resolution (done) ; ~17:40
- AgX with contrast 1.06 / saturation 1.0 looked grey and hazy next to Neutral and ACES at golden hour and noon (Neutral: punchy, slightly neon sky).
  Default grade is now contrast 1.14, saturation 1.10 (`PostSettings` in settings.rs, both the `Default` impl and the preset base).
- Upscaler at 1280x800 (captures `captures/c/up_*`): at scale 0.7, TAAU-lite (`Upscaler::Temporal`, history at output size) keeps door frames, bolt holes
  and lattice detail closer to native than render-res TAA + EASU/RCAS (`Upscaler::Spatial`), which is smoother. Cost at 1920x1200 (best of 2, TAA+bloom+post):
  native 2.88 ms; 0.8: temporal 2.31 / spatial 2.42; 0.7: temporal 2.48 / spatial 2.58 (temporal TAA 1.1-1.3 ms + post 0.7; spatial TAA 0.65 +
  upscale+post 1.4-1.6). Equal cost within noise, so the better image wins: **Temporal is the default**; Spatial stays as the fallback (also used automatically
  when TAA is off below scale 1.0).
- Dynamic resolution: `drs.rs` (pure controller, 9 unit tests on synthetic traces: convergence in 2 quantised steps from 18 ms to 14.1 ms, holds with no
  further change, preset minimum respected, single spike and warm-up ignored, no flip-flop near the knee, recovers in single quanta >= 90 frames apart,
  steps bounded to 0.10 and quantised to 0.05). Wired in renderer.rs (`scale_for`, `drs_sample`, `drs_config`): `RenderSettings::render_scale` is the upper bound while
  `dynamic_resolution` is on; the pixel-bound time is the sum of prepass, gtao, forward, sky_fog, clouds, transparent (+ taa for the Spatial upscaler).
  OFF in `--capture` (forced in capture.rs). Live check with `--bench --set drs=1`: target 9 ms/min 0.6 -> 1152x720 within the run; target 12/min 0.7 -> 0.7.
  Targets are rebuilt on every step (hitch visible as max frame +3 ms in the bench). Default in presets is `dynamic_resolution: false`: the game must turn it on.

### 6. Anti-flicker pass, verification matrix, final numbers (done) ; ~18:30
- Static flicker test (`--seq 12 --yaw 0 --set grain=0`, bunkers 960x600): mean frame-to-frame difference 0.51 levels (= the TPDF dither floor) and ~450 to 500 pixels
  (0.08%) changing by more than 6 levels, all on the one-pixel lattice members of the lattice tower (about 6% of local contrast, inside the brief's 10% bar).
  The Playdead luminance-feedback blend (alpha floor 0.03 to 0.12 from the clipped-history luminance difference) and the softer count reset did not change
  that number (450 -> 494); kept because it is responsive and ghost-free in the fast-yaw sequence.
- A single bilinear history tap instead of Catmull-Rom 5-tap did not make the resolve faster (1.09 vs 1.12 ms, noise): the resolve is not sampler bound; experiment reverted.
- GPU ms per pass at 1920x1200, real level, 17.5 h, best of 2 runs of 4 s under the GPU lock (loaded laptop, +-10% noise):

  | preset | shadows | prepass | gtao | forward | sky_fog | clouds | taa | bloom+meter | post | total GPU |
  |---|---|---|---|---|---|---|---|---|---|---|
  | low (AO off, bloom off) | 0.94 | 1.07 | 0.00 | 5.19 | 0.70 | 0.00 | 1.65* | 0.45 | 0.93 | 11.13 |
  | medium (AO low) | 1.30 | 1.04 | 0.95 | 4.15 | 0.56 | 0.00 | 1.18 | 0.60 | 0.69 | 10.66 |
  | high (AO medium) | 1.73 | 1.19 | 1.20 | 6.12 | 0.65 | 0.71 | 1.41 | 0.67 | 0.83 | 14.70 |
  | ultra (AO high) | 2.32 | 1.25 | 1.35 | 5.72 | 0.62 | 0.96 | 1.31 | 0.65 | 0.77 | 15.15 |
  | high, render scale 0.7 (temporal) | 1.83 | 0.94 | 0.56 | 3.67 | 0.28 | 0.37 | 1.17 | 0.61 | 0.69 | 10.29 |

  (*one noisy Low sample; the same shader measured 1.1 to 1.4 ms in quiet runs.) AO alone by tier (Low/Medium/High GTAO, preset High otherwise): 1.10 / 1.14 / 1.58 ms.
  Against budgets: AO 1.0 to 1.5 (met up to Medium, High tier 1.4 to 1.6 measured), TAA 1.0 (1.1 to 1.6: over by 0.1 to 0.6), bloom+meter+tonemap+upscale 1.5 (1.3 to 1.5 met).
  The High preset total (14.7 ms) sits at the 14.6 ms target with shadows, AO, TAA and post all on; dynamic resolution absorbs the rest.
- Captures judged (opened with the Read tool), all at 1280x800: `captures/c/final_{17.5,12,23}/{spawn,closeup,bunkers,containers,aerial}.png`,
  `captures/c/{aolit0,aolit2,aolit3}` (AO off/medium/high lit), `captures/c/aodbg2` (AO debug), `captures/c/{taa0,taa1}`, sequences `captures/c/seq_taa{0,1b,2}`,
  tonemappers `captures/c/tm{0,1,2}_{17.5,12}` and `night_tm{1,2}`, upscalers `captures/c/up_*`, night bloom `captures/c/night_{bk0,bk0.03,cap}`.
  What they show: AO gives contact creases between stacked barrels and under crate/plank edges, weapon and sky exactly 1.0 (no halos, nothing cast onto the weapon);
  TAA removes lattice/fence/wire aliasing completely at rest, the weapon edge stays crisp and ghost-free at 4 degrees per frame yaw; golden hour has no clipped or neon
  highlights with AgX (Neutral's sky is a little neon, ACES warmer and flatter); night (23 h) keeps moonlit ground readable, lamps glow without haze, stars survive TAA.
- Still wrong / known:
  1. Texture mip bias for the jitter (forward.wgsl, engineer A) is not applied; TAAU at 0.7 loses a little micro-detail versus native (bolt holes, door seams).
  2. Thin one-pixel geometry (the lattice tower) still shows ~6% frame-to-frame flicker at rest. A reactive mask or FSR2-style locks would fix it; not done.
  3. TAA has no previous-depth disocclusion test, only variance clipping + the weapon-layer flag: dark-on-dark disocclusions of world objects can still leave a faint ghost.
  4. Transparents are still drawn before TAA (wave 3 moves them after the resolve; nothing in the resolve depends on that).
  5. `RenderSettings::dynamic_resolution` defaults to false in every preset (benchmarks and captures need a fixed scale): the game (kestrel) must switch it on; render targets are
     rebuilt on each scale step (a +3 ms hitch seen in the bench), so the controller spaces steps >= 17 frames apart and quantises to 0.05.
  6. The AO "denoise" is the plane-aware 3x3 reconstruction kernel in the upsample plus the temporal integration of TAA; there is no separate XeGTAO-style edge-packed denoise pass.
     With TAA off, fine AO noise is visible on open ground (AO is off on Low, so only Medium+TAA-off shows it).
  7. `lighting_bindings.wgsl` still says `ao_tex` is R8Unorm (stale comment, lighting owner); README section 2/7 (render foundation) still describes AO as R8 and TAA/bloom/post as stubs.
  8. Auto-exposure measures the post-TAA image of the current frame but the controller is fed a reading 2 to 3 frames old; at a hard cut the first ~2 frames use the model's EV only.

## Blueprint Bin guides

(All ratings 0 to 5, honest; "counterfactual" = what I/we would have built without the guide.)

## ambient-occlusion--gametechdev-xegtao (library/guides/realistic-lighting/ambient-occlusion/ambient-occlusion--gametechdev-xegtao.md)
- Used for: the whole AO pass (`passes/gtao.rs`, `shaders/gtao.wgsl`, `gtao_hooks.wgsl`). Built by the previous engineer from it and the research brief; I re-read it this session
  and checked the shipped shader against it. I only changed the upsample pass (`gtao_upsample`) and measured/tuned cost.
- Adopted: far-biased depth pyramid reduction (0.75R weighting), slice/step presets, noise = Hilbert 64x64 index + 288 per frame through the R2 sequence (constants
  0.75487766625 / 0.56984029100), sample distribution power 2, radius multiplier 1.457, falloff 0.615, mip bias 3.3, final power 2.2, 0.03 floor, small-radius
  fade 0.5*sat((10-rho)/100), bent-normal moments U/J rotated to the eye direction, "never let the bent normal leave the hemisphere" style guards.
- Not used / wrong / missing: the edge-packed denoise pass (we use a plane-distance-weighted upsample + TAA instead); the guide's depth-edge quantisation (2.9, bytes) is a lot of
  machinery that the half-resolution + depth-aware upsample made unnecessary. It does not cover reverse-Z, the first-person layer, half-resolution upsampling, or the
  wgpu storage-format restriction (that came from the research brief). The text is extremely dense: it reads like a compressed shader, formula by formula.
- Helpfulness: 4 (the constants and slice/bent-normal maths are directly usable and I would not have remembered the exact noise/hilbert recipe; dense but accurate).
- Counterfactual: a plain horizon-based AO from memory (random-rotated slices, linear depth, no bent normals, simple bilateral blur): visibly noisier, no multi-bounce-ready bent normal.

## ambient-occlusion--n8python-n8ao (library/guides/realistic-lighting/ambient-occlusion/ambient-occlusion--n8python-n8ao.md)
- Used for: nothing in the shipped code. Read as a cross-check of the alternative (hemisphere probe SSAO with history that accumulates only while the camera matrices are unchanged).
- Adopted: the idea that history should be invalidated on camera change (we get it from TAA's own reprojection instead); nothing else.
- Not used / wrong / missing: probe-based SSAO is a noisier, costlier estimator than horizon integration; accumulation-only-when-static does not fit a first-person shooter.
  The guide itself says its denoiser/compositor mathematics are not shown.
- Helpfulness: 1 (it confirmed the choice not to use probes; no mechanism I could lift).
- Counterfactual: identical result.

## temporal-aa-upscaling--playdeadgames-temporal (library/guides/distinct-look/temporal-aa-upscaling/temporal-aa-upscaling--playdeadgames-temporal.md)
- Used for: `shaders/taa.wgsl`: depth dilation (nearest depth of the neighbourhood, then velocity at the winning tap: `taa_resolve` loop over the cross), history at uv - velocity,
  variance/AABB clip toward the box centre (`clip_to_box`), the luminance-difference feedback blend h = 0.88 + 0.09 (1-d)^2 (`fb`/`amin_base`), YCoCg (weighted), Halton(2,3) (`taa.rs::halton`).
- Adopted: exactly those; its validation advice (record the winning depth tap, test reversed Z, invalidate on resize/cut) shaped `TaaPass::reset/valid`.
- Not used / wrong / missing: nothing about producing the velocity buffer, sky/background, the first-person weapon (the ghost on dark asphalt was found only by a frame sequence and fixed by a
  layer flag in the history alpha), pre-exposure, bicubic history, jitter-sign calibration for our projection, or upscaling (the guide itself says it is not a temporal upscaler).
  The 4-tap adaptive footprint and motion blur were skipped. Its feedback values give a 3 to 12% current weight: fine at rest, too sticky for fast turns (we raise the floor with speed).
- Helpfulness: 3 (solid, accurate orientation for the core resolve; the research brief had the same mechanisms and more of them).
- Counterfactual: I would have written Karis-style clipping from memory; the same TAA with a slightly different anti-flicker term.

## spatial-image-upscaling--blinue-magpie (library/guides/run-fast/spatial-image-upscaling/spatial-image-upscaling--blinue-magpie.md)
- Used for: `shaders/upscale.wgsl` (the 12 taps, luma proxy G + (R+B)/2, bilinear-weighted gradient/strength accumulation, kernel rotation and stretch, weight polynomial
  [25/16 (0.4q-1)^2 - 9/16] (lq-1)^2, inner-tap clamp, fallbacks) and `rcas()` in `shaders/post.wgsl` (ring min/max limiter, shared weight, noise damping).
- Adopted: all constants and formulas as written; the proposed guards (bilinear fallback on a bad weight sum).
- Not used / wrong / missing: no advice for HDR or pre-exposed input (it assumes [0,1]): I run both in a luma-compressed space t = c/(1+luma) and invert after.
  Quality verdict from our captures: on a static frame the temporal path beats it at 0.7 and 0.8 for the same cost, so this ships as the fallback, not the default.
  No timing guidance beyond "measure".
- Helpfulness: 4 (the description is precise enough to implement the kernel without ever seeing the source; I had no way to recall those constants).
- Counterfactual: a Lanczos-2 / bicubic upscale plus unsharp mask: softer edges, haloing on diagonal edges.

## adaptive-render-quality--starknightt-firefly-jar (library/guides/run-fast/adaptive-render-quality/adaptive-render-quality--starknightt-firefly-jar.md)
- Used for: framing only: "separate pixel cost from fixed cost" became the pixel-bound / fixed split in `drs.rs` (t(s) = F + P s^2 from per-pass GPU times).
- Adopted: excluding warm-up/transition frames from the sample; keeping UI at display resolution.
- Not used / wrong / missing: its governor is a trial-and-roll-back experiment (try 0.8, compare fps over two seconds), which is the wrong tool when per-pass GPU timestamps exist; it gives no
  thresholds, step sizes, hysteresis or latency handling, and says so ("the test does not establish internal sampling durations").
- Helpfulness: 1 (it confirmed the principle; every number in the controller came from the research brief and my own tests).
- Counterfactual: the same controller.

## External references

## docs/references/temporal-post-performance.md (R/docs/references)
- Used for: TAA (3.1) and the TAAU-lite accumulation (3.2) in `taa.rs`/`taa.wgsl` (count-in-alpha, Catmull-Rom 5-tap with the exact weight formulas, dilation, YCoCg + Karis weights, sky
  reprojection from rotation, jitter length ceil(8/s^2), the history-rescale by the exposure ratio); bloom (3.4: 13-tap taps and weights, Karis first mip, tent upsample, energy-preserving lerp);
  exposure (3.5.1/3.5.2: metering design, centre weight, viewmodel exclusion, asynchronous readback); tonemappers (3.5.3: AgX constants, Neutral formula, ACES), grading/dither (3.5.4); DRS controller
  (3.3: F + P s^2 model, quantisation, down fast / up slow, spacing, 10% bands) in `drs.rs`.
- Adopted: nearly all of the above as written; its validation checklists became the sequence/flicker/static tests (jitter sign, weapon ghost, static flicker metric).
- Not used / wrong / missing: histogram metering (a centre-weighted log average of a small mip was enough); the AgX matrix grouping is ambiguous in the text (I verified numerically that each listed
  vec3 is a column: neutral stays neutral) and the sRGB<->Rec.2020 pair must be derived (done, checked to invert); it asks for the bloom without any input cap, which at night made a lamp-strip veil the weapon
  (we cap the pyramid input); "dither in linear for sRGB targets is wrong" is mentioned but not solved (solved by dithering the encoded value and converting back); no mention of the wgpu map-after-submit rule for the readback.
  Its cost estimates were close: TAA 1.0 to 1.5 (measured 1.1 to 1.6), bloom 0.3 to 0.5 (0.45 measured without the meter).
- Helpfulness: 5 (this is the document that made a one-person implementation of the whole chain feasible in a session).
- Counterfactual: I would have built TAA/bloom/ACES from memory in about the same structure, but without AgX constants, the exact Catmull-Rom 5-tap, the DRS step rules or the TAAU mapping, and with more rework.

## docs/references/gi-ao-reflections.md (sections 1, 2, 3.0, 3.1 read)
- Used for: the AO output format decision (Rgba8Unorm, rgb bent normal, a AO) and the wgpu 31 storage-texture format finding (R8Unorm/R16Float/Rg16Float are NOT write-only storage by
  default): without it the AO pass would have hit a validation error; the GTAO pass layout (prefilter / main / denoise, skip sky and viewmodel). The predecessor followed 3.1; I checked the result against it.
- Adopted: the format table (also used for the TAA history Rgba16Float and the meter buffer choices), the three-pass structure, viewmodel/sky exclusion rule.
- Not used / wrong / missing: the dedicated denoise pass with the R32Uint edge image (replaced by a plane-weighted upsample); 3.2 to 3.7 (SSILVB, probes, SSR) are other engineers' areas.
- Helpfulness: 4 (the format finding alone is worth it; the rest overlaps with the XeGTAO guide).
- Counterfactual: I would have tried R8Unorm storage first and found out from a validation panic.

## Needed and not covered by any source
AgX matrix orientation; jitter sign conventions against OUR projection (derived and checked by the static-shake / history-address reasoning in taa.wgsl); first-person weapon layer
handling in history (found by a frame sequence); bloom halo control for extreme emissives; wgpu map_async-after-submit and 3-slot ring for a non-blocking GPU readback; sRGB-format dithering; synthetic-trace tests for the DRS controller.
