# Temporal AA, post-processing and integrated-GPU performance: external references

Scope: TAA and temporal upscaling, dynamic resolution, bloom, exposure and display transform, grading, optional cinematic effects, Intel iGPU performance, texture compression, geometry scaling. Written for the Kestrel Range engine (Rust, wgpu 31, Vulkan/ANV, WGSL, Forward+ with depth+normal+velocity prepass, reverse-Z infinite projection, Rgba16Float HDR, Arc 140V at 1920x1200).

Conventions. `[Sn]` = a source in section 1. "(our judgement)" = our own inference or recommendation, not stated by a source. "(derived)" = our arithmetic from numbers in a source. "(unverified)" = from general knowledge, not confirmed in any source we read; verify before relying on it. Every number without a tag is a bug in this document: report it.

Two corrections to the project facts that matter for performance work:
- Lunar Lake (Core Ultra 7 258V) uses on-package LPDDR5X, not socketed DDR5. The Arc 140V has 8 Xe2 cores in 2 render slices, an 8 MB L2 and an additional 8 MB memory-side cache; GPU-side DRAM latency was measured above 400 ns; measured GPU DRAM traffic in tests was around 63 GB/s, well below the theoretical peak [S25]. Theoretical peak for LPDDR5X-8533 on a 128-bit bus is 136.5 GB/s (derived; the 128-bit width is unverified). Plan for an effective 60 to 90 GB/s for a renderer (our judgement).
- Peak FP32 is about 4 TFLOPS (derived: 8 cores x 128 lanes x 2 flops x about 1.95 GHz [S25]). Bandwidth, not ALU, is the first limit for full-screen passes; the second limit is sampler latency for dependent texture chains (POM).

## 1. Source index

Depth: 5 = primary, complete, directly implementable; 3 = useful but partial or secondary; 1 = context only.

| id | title | author / org | year | URL | type | depth | status | what it gives us |
|---|---|---|---|---|---|---|---|---|
| S1 | High Quality Temporal Supersampling | Brian Karis, Epic | 2014 | https://de45xmedrsdbp.cloudfront.net/Resources/files/TemporalAA_small-59732822.pdf (slides; also advances.realtimerendering.com/s2014/ index lists epic/TemporalAA.pptx) | slides (PDF) | 5 | READ fully (text extracted with pdftotext; images not seen) | Halton(2,3) jitter, luma-weighted tonemap accumulation, Gaussian reconstruction, dilated velocity, YCoCg clip, responsive-AA stencil, anti-flicker ideas, mip bias |
| S2 | An Excursion in Temporal Supersampling | Marco Salvi, NVIDIA | 2016 | https://developer.download.nvidia.com/gameworks/events/GDC2016/msalvi_temporal_supersampling.pdf | slides with speaker notes | 5 | READ fully | Variance clipping (mean, sigma, gamma=1), EMA 10/90, flicker mechanism, 3x3 longest-motion-vector rule, large-window VC via prefiltered moments |
| S3 | A Survey of Temporal Antialiasing Techniques | Yang, Liu, Salvi (Eurographics STAR) | 2020 | https://diglib.eg.org/handle/10.1111/cgf14018 (PDF via diglib bitstream) | survey paper | 5 | READ partly (sections on jitter, reprojection, accumulation, resampling blur, rectification blur; not the upsampling/ML chapters in depth) | alpha=0.1 effective-sample table, count-in-alpha accumulation, dilation, mip bias formula, Catmull-Rom history, sharpening, stencil/reactive handling, who uses what |
| S4 | Dynamic Temporal Antialiasing and Upsampling in Call of Duty | Jorge Jimenez, Activision | 2017/2018 | https://www.activision.com/cdn/research/Dynamic_Temporal_Antialiasing_and_Upsampling_in_Call_of_Duty_v4.pdf | slides (PDF) | 5 | READ mostly (text; formulas partly garbled in extraction, code reconstructed from structure) | 5-tap and 1-tap spatio-temporal Catmull-Rom history sampling, why bicubic works, dynamic jitter vs velocity, half-res packed nearest-velocity, TU2x/TU4x cost on PS4, vary AA instead of resolution |
| S5 | Temporal Upscaling: Past, Present, Future (FSR 2.2 internals) | Stephan Hodes, AMD | 2023 | https://gpuopen.com/gdc-presentations/2023/GDC-2023-Temporal-Upscaling.pdf | slides (PDF) | 5 | READ fully | FSR2 pass list, Lanczos accumulate (alpha=max(Omega,0)/tau), previous-depth reconstruction, depth clip, locks for thin features, YCoCg prepare, reactive and T&C masks, SPD exposure |
| S6 | FidelityFX Super Resolution 2.0 (GDC 2022) | AMD | 2022 | https://gpuopen.com/gdc-presentations/2022/GDC_FidelityFX_Super_Resolution_2_0.pdf | slides (PDF) | 4 | READ partly (text skim of the algorithm and optimisation sections) | disocclusion MinDepthSep, blurred new sample on disocclusion, lock lifetime = jitter sequence length, reversible tonemap per pixel, Lanczos LUT or approximation, cache splitting, 17 us auto exposure |
| S7 | FSR 2 README (integration guidance) | AMD (GPUOpen-Effects/FidelityFX-FSR2) | 2022 | https://github.com/GPUOpen-Effects/FidelityFX-FSR2/blob/master/README.md | docs | 4 | READ partly (first 100k of 123k chars, via summarising fetch) | preset ratios, mip bias formula, jitter phase counts, reactive mask clamp 0.9, "post effects after upscaler" |
| S8 | FidelityFX SDK, Super Resolution temporal manual page | AMD | 2024 | https://gpuopen.com/manuals/fsr_sdk/techniques/super-resolution-temporal/ | docs | 3 | READ fully (integration contract only; the pass internals are not described there) | jitter NDC formula, Halton[2,3], phase count ceil(8 n^2), motion vector conventions, exposure formula, reset flag |
| S9 | FSR 1 overview page | AMD | 2021 | https://gpuopen.com/fidelityfx-superresolution/ | docs | 3 | READ fully | EASU + RCAS structure, run after AA, ideally after tonemap, grain after upscaling, cost table |
| S10 | Intel XeSS API Developer Guide v1.1 | Intel | 2022 | https://cdrdv2-public.intel.com/774340/intel-xe-super-sampling-xess-api-developer-guide-v1.1.pdf | vendor guide | 4 | READ partly (jitter, mip bias, motion vector conventions, exposure; concepts only) | jitter in [-0.5,0.5], sequence length 8*scale^2, mip bias log2(in/target), dilated vs undilated MVs, exposure handling |
| S11 | Next Generation Post Processing in Call of Duty: Advanced Warfare (author's page with Q&A) | Jorge Jimenez | 2014 (page updated 2023) | https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare | author page + comments | 3 | READ partly: page text and comments only. The 408 MB .pptx was NOT downloaded | bloom pyramid, firefly weight 1/(1+luma), tent upsample, bloom mix 0.04, "blur each mip before upsampling" correction, DOF and motion blur design notes |
| S12 | Physically Based Bloom | learnopengl.com guest article (implements the Jimenez CoD:AW method; author not confirmed) | 2022 | https://learnopengl.com/Guest-Articles/2022/Phys.-Based-Bloom | tutorial (guest article) | 4 | READ fully | exact 13-tap weights, Karis group formula, tent weights, radius 0.005, 5-6 mips, strength 0.04, black-box fix, R11G11B10F |
| S13 | PBR Neutral Tone Mapper | Khronos | 2024 | https://github.com/KhronosGroup/ToneMapping/blob/main/PBR_Neutral/README.md | spec/README | 5 | READ fully | full algorithm and constants, design goals |
| S14 | three.js tonemapping shader chunk (AgX, ACES, Neutral) | three.js authors | current | https://raw.githubusercontent.com/mrdoob/three.js/master/src/renderers/shaders/ShaderChunk/tonemapping_pars_fragment.glsl.js | source code (reference, constants only) | 4 | READ (via summarising fetch; constants only, no code copied) | AgX inset/outset matrices, EV range, 6th-order contrast polynomial, order of operations |
| S15 | ACES Filmic Tone Mapping Curve | Krzysztof Narkowicz | 2016 | https://knarkowicz.wordpress.com/2016/01/06/aces-filmic-tone-mapping-curve/ | blog | 4 | READ fully | 5-constant fit, max error 0.0138, oversaturates highlights |
| S16 | Tone Mapping (survey with code) | 64 (64.github.io) | 2019 | https://64.github.io/tonemapping/ | blog | 3 | READ fully | Hable/Uncharted2 constants, Hill ACES matrices and RRT/ODT fit, Reinhard variants |
| S17 | Filmic Tonemapping with Piecewise Power Curves | John Hable | 2017 | http://filmicworlds.com/blog/filmic-tonemapping-with-piecewise-power-curves/ | blog | 4 | READ fully | toe/linear/shoulder parameterisation, suggested defaults, invertible |
| S18 | Tony McMapface | Tomasz Stachowiak (h3r2tic) | 2023 | https://github.com/h3r2tic/tony-mc-mapface | README | 3 | READ fully (README only; LUT file and generator NOT inspected) | goals and properties of a neutral LUT-based display transform; license Apache-2.0 or MIT |
| S19 | Moving Frostbite to Physically Based Rendering 3.0 (course notes) | Lagarde, de Rousiers | 2014 | https://seblagarde.wordpress.com/wp-content/uploads/2015/07/course_notes_moving_frostbite_to_pbr_v32.pdf | course notes | 5 | READ partly (photometric units and exposure sections 4.x and 5.1; pre-exposure) | EV100, K=12.5, exposure listing (1.2*2^EV100), EC offset, pre-exposure of light buffer |
| S20 | Automatic Exposure Using a Luminance Histogram | Bruno Opsenica | 2019 | https://bruop.github.io/exposure/ | blog | 4 | READ fully (via summarising fetch) | 256-bin compute histogram, bin 0 discard, weighted log average, EV100 and exposure formulas |
| S21 | Dithering part three: real world 2D quantization dithering | Bart Wronski | 2016 | https://bartwronski.com/2016/10/30/dithering-part-three-real-world-2d-quantization-dithering/ | blog | 4 | READ fully | triangular noise, interleaved gradient noise formula, blue noise tile, avoid Bayer |
| S22 | Developer and Optimization Guide for Intel Processor Graphics Gen11 API | Intel | 2019 | https://www.intel.com/content/www/us/en/developer/articles/guide/developer-and-optimization-guide-for-intel-processor-graphics-gen11-api.html | vendor guide | 4 | READ fully (via summarising fetch) | bandwidth rules, sample_d at 1/4 rate, no aniso on sRGB, 8x8 groups, <=16 temporaries |
| S23 | Intel Processor Graphics Xe-LP API Developer and Optimization Guide | Intel | 2021 | https://www.intel.com/content/www/us/en/developer/articles/guide/lp-api-developer-optimization-guide.html | vendor guide | 5 | READ fully (via summarising fetch) | primitive:pixel ratio < 1:4, vertex fetch 8 attrs/clk and 2 vertices/clk, VK_ATTACHMENT_STORE_OP_DONT_CARE, tile-based rendering notes, Vulkan advice |
| S24 | Intel Arc A-series Graphics Gaming API Developer and Optimization Guide | Intel | 2022 | https://www.intel.com/content/www/us/en/developer/articles/guide/arc-a-series-gaming-api-developer-optimization.html | vendor guide | 5 | READ fully (via summarising fetch) | Xe-HPG rules (same family as Xe2), barrier cost, LOAD_OP_CLEAR, instruction cost table, SoA vertex streams, use CPU occlusion culling |
| S25 | Lunar Lake's iGPU: Debut of Intel's Xe2 | Chips and Cheese | 2024 | https://chipsandcheese.com/p/lunar-lakes-igpu-debut-of-intels | analysis | 4 | READ fully (via summarising fetch; bandwidth numbers are from charts and partly inferred by the fetcher) | Arc 140V cache sizes, LPDDR5X, latency, measured bandwidth, 2 render slices |
| S26 | Dynamic Resolution Rendering (sponsored feature) | Doug Binks, Intel | 2011 | https://gamedeveloper.com/business/sponsored-feature-dynamic-resolution-rendering | article | 3 | READ fully (via summarising fetch; the control-law formula is an image and was NOT readable; the Intel-hosted PDF returned HTML) | viewport-based scaling, GPU time vs wall time, UI at native, mip bias -0.5, upscaler cost ladder, power saving |
| S27 | Masked Software Occlusion Culling | Hasselgren et al., Intel | 2016 | https://www.intel.com/content/www/us/en/developer/articles/technical/masked-software-occlusion-culling.html | landing page | 2 | READ partly (abstract page only; paper NOT read) | 98 % of full-depth-buffer culling, 3x faster than prior CPU work, library on GitHub |
| S28 | meshoptimizer README | Arseny Kapoulkine | current | https://github.com/zeux/meshoptimizer/blob/master/README.md | docs | 5 | READ partly (first 100k of 118k chars) | pipeline order, ACMR/ATVR targets, overdraw threshold 1.05, quantisation, shadow index buffer, simplification options, LOD error formula |
| S29 | Understanding BCn Texture Compression Formats | Nathan Reed | 2012 | https://www.reedbeta.com/blog/understanding-bcn-texture-compression-formats/ | blog | 5 | READ fully (via summarising fetch; per-mode BC7 bit layouts are not in the article) | block sizes, endpoints, which format for which data |
| S30 | Real-Time DXT Compression | J.M.P. van Waveren, id Software | 2006 | https://www.quaddicted.com/webarchive/mrelusive.com_20170131/publications/papers/Real-Time-Dxt-Compression.pdf | paper (archived copy) | 5 | READ partly (bounding-box and inset method, alpha block code; later sections skimmed) | bounding-box endpoints with 1/16 inset, 5:6:5 rounding, BC4-style alpha block |
| S31 | Real-Time YCoCg-DXT Compression | van Waveren, Castano | 2007 | https://developer.download.nvidia.com/whitepapers/2007/Real-Time-YCoCg-DXT-Compression/Real-Time%20YCoCg-DXT%20Compression.pdf | paper | 4 | READ partly | YCoCg-DXT5 layout, scale trick, 3-instruction decode |
| S32 | Real-Time Normal Map DXT Compression | van Waveren, Castano | 2008 | https://developer.download.nvidia.com/whitepapers/2008/real-time-normal-map-dxt-compression.pdf | paper | 3 | READ partly (found by search and grepped for 3Dc/BC5 statements only) | BC5 (3Dc) gives clearly best normal map quality; DXT5nm otherwise |
| S33 | bc7enc16 | Rich Geldreich | 2020 | https://github.com/richgel999/bc7enc16 | repo README | 3 | READ fully (README only; no source copied) | mode 1 + mode 6 only encoder, perceptual metric, speed/quality benchmark |
| S34 | A Fast and Stable Feature-Aware Motion Blur Filter | Guertin, McGuire, Nowrouzezahrai | 2013 | https://research.nvidia.com/sites/default/files/pubs/2013-11_A-Fast-and/Guertin2013MotionBlur-small.pdf | tech report | 3 | READ partly (intro, section 3 on tile-based dominant velocity; appendix pseudocode not extracted) | tile-max velocity structure, about 3 ms at 1280x720 on GTX 480; the McGuire 2012 I3D paper itself was NOT obtained |
| S35 | Mipmapping Normal Maps | Michael Toksvig, NVIDIA | 2004 | https://developer.download.nvidia.com/whitepapers/2006/Mipmapping_Normal_Maps.pdf | tech brief | 4 | READ partly | Toksvig factor ft = |Na| / (|Na| + s(1-|Na|)) |
| S36 | Specular Antialiasing (GDC 2016) | Anton Kaplanyan, NVIDIA | 2016 | https://developer.download.nvidia.com/gameworks/events/GDC2016/akaplanyan_specular_aa.pdf | slides | 3 | READ partly | why specular sparkles, limits of Toksvig/Hill/Vlachos fixes |
| S37 | wgpu docs: PresentMode, Queue::get_timestamp_period; Mesa/Wayland FIFO news | wgpu project, Phoronix | 2024-25 | https://docs.rs/wgpu/latest/wgpu/struct.Queue.html ; https://www.phoronix.com/news/Mesa-24.3-Vulkan-FIFO | docs/news | 2 | READ partly (search snippets plus one doc page) | timestamp period caveat, Fifo guaranteed, Mailbox on Wayland/Vulkan, Wayland FIFO needs Mesa 24.3+ |
| S38 | MSAA Resolve Filters | Matt Pettineo | 2012 | https://mynameismjp.wordpress.com/2012/10/28/msaa-resolve-filters/ | blog | 2 | READ fully but little relevant (resolve filter widths only) | filter width 2 to 3 px suggestion for B-spline |

NOT READ (could not obtain or deliberately skipped; no brief relies on these):
- Pedersen, "Temporal Reprojection Anti-Aliasing in INSIDE" (GDC 2016): the slide PDF URL returned an error page; the Playdead GitHub shader path returned 404. INSIDE facts used here come only via S3.
- Emilio Lopez "Temporal AA and the quest for the Holy Trail": host did not resolve. Alex Tardif TAA/upscaling pages: 404. Pettineo's TAA article: not fetched.
- McGuire et al., "A Reconstruction Filter for Plausible Motion Blur" (I3D 2012): page content was empty; only the 2013 follow-up report [S34] was read.
- Jimenez CoD:AW .pptx (408 MB, not downloaded), Jimenez "Filmic SMAA" paper, Drobot HRAA, Marrs "Adaptive TAA" chapter (downloaded, not read).
- Troy Sobotka's original AgX repository (only the three.js port was read, [S14]); Uchimura "HDR theory and practice"; Hable's original "Filmic Tonemapping Operators" post; Bart Wronski's exposure/localised tonemapping posts; Alex Tardif "Automatic exposure".
- Aaltonen/Haar "GPU-Driven Rendering Pipelines"; Intel Dynamic Resolution Rendering PDF (returned HTML); Mesa ANV driver notes; Intel's Xe2-specific developer guide (none found; Xe-LP and Xe-HPG guides used as proxies).
- BC7 per-mode bit layouts (Microsoft/Khronos Data Format spec) were not read; BC7 layout statements in section 3.8 beyond S29/S33 are marked unverified.

## 2. Recommended design for Kestrel Range

One page. All millisecond figures are estimates at 1920x1200 on the Arc 140V (our judgement, scaled from the cited numbers); every one must be replaced by a measurement from the per-pass timers.

### 2.1 Pipeline shape

1. Render at `render_scale` s in [0.6, 1.0] with Halton(2,3) jitter, texture mip bias, prepass velocity (dilated in the resolve).
2. Pre-expose: multiply forward output by last frame's exposure scale in the forward epilogue [S19] so `hdr[0]` holds roughly camera-relative values (mid grey near 0.18). TAA weighting, bloom and Float16 range all benefit.
3. TAA resolve in compute, YCoCg, luma-weighted accumulation, variance clipping, Catmull-Rom history, count-in-alpha. Two modes sharing one shader:
   - native (s = 1.0): history at render = output resolution.
   - upscale (s < 1.0, "TAAU-lite"): history at OUTPUT resolution; each output pixel gathers current render-resolution samples with a Gaussian or Lanczos-2 kernel. This is FSR2 without locks, in one pass [S5, S6].
4. Bloom (CoD:AW chain, 6 mips) from the resolved image at output resolution half size; exposure histogram from a small mip; both read the TAA output [S1: TAA is a firewall for post].
5. One fused final pass at output resolution: sharpen (RCAS-style) + bloom add + exposure + AgX (or Neutral) + grade + vignette + grain + dither + sRGB. Then UI at native resolution [S26].

### 2.2 Choices per tier

| | Low | Medium | High | Ultra |
|---|---|---|---|---|
| render_scale range (DRS) | 0.60 to 0.85, start 0.70 | 0.65 to 1.0, start 0.80 | 0.75 to 1.0, start 0.90 | 0.85 to 1.0, start 1.0 |
| upscaler | TAAU-lite | TAAU-lite | TAAU-lite below 1.0, native TAA at 1.0 | native TAA; TAAU-lite only when DRS drops |
| jitter length | ceil(8/s^2), 8 to 32 [S8, S10] | same | same | 8 at s=1 [S1, S3] |
| history format | Rgba16Float (alpha = sample count) | same | same | same |
| bloom | 4 mips, no dirt | 5 mips | 6 mips | 6 mips + dirt option |
| exposure | log-average of mip, 64-bin | 256-bin histogram | 256-bin histogram | 256-bin histogram |
| display transform | AgX | AgX | AgX (+ LUT grade option) | AgX |
| motion blur / DOF | off | off | camera+object blur optional | blur + ADS DOF optional |
| texture format | BC1 albedo, BC5 normal, BC7 ORM, BC4 height; 512 px | same at 1024 | same at 1024 | same, 2048 hero |
| POM | off beyond 5 m, 6 steps | 8 steps beyond-fade 8 m | 12 steps, fade 10 m | 16 steps, fade 12 m |

### 2.3 Expected cost (GPU ms at 1920x1200; all our judgement, to be measured)

| pass | s = 1.0 native | s = 0.7 TAAU-lite | basis |
|---|---|---|---|
| TAA resolve | 1.0 to 1.5 | 1.4 to 2.2 | about 80 MB of traffic per frame native (derived: Rgba16F color+history read, history write, depth, velocity at 2.3 Mpx) at 60 to 90 GB/s plus ALU; PS4 TU2x measured 0.67 to 1.26 ms at 1080p output [S4] with higher bandwidth than ours |
| bloom (6 mips) | 0.3 to 0.5 | 0.3 to 0.5 | half-res first mip, R11G11B10F or Rgba16F |
| exposure histogram | 0.05 to 0.1 | 0.05 to 0.1 | reads a 480x300 mip (FSR2 SPD auto exposure was 17 us at 1080p on a discrete GPU [S6]) |
| final fused pass + UI | 0.5 to 0.8 | 0.5 to 0.8 | 18 MB read, 9 MB write at output res |
| total post chain | 2.0 to 2.9 | 2.3 to 3.6 | |
| forward + prepass saved by s | 0 | about 3.5 to 5.5 | if both are pixel-bound: (1 - s^2) x 11.8 ms = 6.0 ms at s=0.7 (derived from the measured 10.0 + 1.8) |

Net: TAAU-lite at 0.7 to 0.8 pays for itself by 2 to 4 ms and removes the TAA-resolution coupling to dynamic resolution. The ARCHITECTURE.md budget (TAA 1.0 + post 1.6 = 2.6 ms) is tight for native; DRS absorbs the difference.

### 2.4 Why not the FSR1-style spatial path as the default

EASU+RCAS after a render-resolution TAA is the cheapest path (FSR1 budget: 0.5 ms or less at 1440p on a mainstream discrete GPU [S9]; our estimate 0.4 to 0.8 ms at 1920x1200). But [S6] states FSR1 needs a high-quality anti-aliased source and degrades as source resolution falls (shimmer and poor edge reconstruction), and with history at render resolution every DRS step forces a history resample (blur) or reset. TAAU-lite recovers real sub-pixel detail from the jitter and keeps the history independent of render scale [S4: "vary the antialiasing quality, not the resolution"]. Recommendation: stage 1 ships native-resolution TAA + RCAS-style sharpen + bilinear/Catmull upscale (matches ARCHITECTURE.md as written); stage 2 adds the output-resolution TAAU-lite branch; keep stage 1 as the "compat/Low-power" fallback.

### 2.5 DRS target and pacing

- Target GPU time = 0.88 x refresh period = 14.6 ms at 60 Hz (our judgement; leaves about 2 ms for CPU, present and driver jitter).
- On a 60 Hz display with no VRR, a steady 45 fps judders; prefer holding 60 (DRS) or an exact 30 cap. Treat "45 to 60" as the acceptable floor, not as a pacing target (our judgement).
- Battery profile: lower the target and the maximum scale; S26 reports about 0.7x package power when halving resolution under vsync.

### 2.6 Biggest performance levers for our measured frame (details in section 4)

1. Light clustering instead of 56 brute-force lights; 2. BC-compressed material arrays and no anisotropic filtering on sRGB albedo [S22-S24]; 3. POM: fewer dependent steps, textureSampleLevel with a precomputed LOD instead of gradient samples, BC4 height; 4. triangle budget (1.9 M tris is about 3x the Xe-LP guide's 1 triangle per 4 pixels ratio [S23]); 5. render scale.

## 3. Implementation briefs

### 3.1 TAA (native resolution and the shared core)

#### Mechanism, in order

Per frame, before the forward passes:

1. Jitter. Pick `(jx, jy)` from Halton(2,3), index i = 1..N, value `h - 0.5`, giving offsets in [-0.5, 0.5) render pixels [S1, S8, S10]. N: 8 at native scale (UE4 default) or 16 (INSIDE) [S3]; for upscaling N = ceil(8 / s^2), i.e. ceil(8 n^2) with n = 1/s [S8, S10]. Presets from FSR2: 1.5x gives 18, 1.7x gives 23, 2.0x gives 32 [S7]. Cap N at 32 (our judgement). Keep the sequence index when N changes; do not reset.
2. Apply to the projection as an NDC translation. FSR2 contract [S8]: `jitter_ndc.x = 2 * jx / render_w`, `jitter_ndc.y = -2 * jy / render_h` where jx, jy are in render pixels with y pointing down. If your `jy` is defined with y up (NDC up), do not negate. Karis' form: add `(2*sample - 1)/size` to `ProjMatrix[2][0]` and `[2][1]` [S1]. Our globals: `proj`, `view_proj` jittered; `*_nj` unjittered; `jitter.xy` current, `.zw` previous. Velocity must use the unjittered matrices [S1, S8], which `view_proj_nj` / `prev_view_proj_nj` already provide.
3. Texture mip bias, applied in the shader (our judgement: wgpu's `SamplerDescriptor` has `lod_min_clamp`/`lod_max_clamp` but no bias (unverified), so use `textureSampleBias`). Formulas from sources: FSR2 `log2(render/display) - 1` [S7]; XeSS `log2(input/target)` (example -1 at 2x) [S10]; Survey `-0.5*log2(effective samples per input pixel)`, with "a less aggressive bias between this value and 0 often preferred" for stability and cache efficiency [S3]; Binks used -0.5 [S26]. Our default: `bias = clamp(log2(s), -1.0, 0.0)` (the XeSS form), reduced by 0.25 on materials with the detail layer (our judgement). Verify by looking at a distant brick wall: should be crisp but not crawling.
4. Velocity (prepass): `uv_cur - uv_prev` from `view_proj_nj` and `prev_view_proj_nj` and the previous model matrices [ARCH]. Skinned/animated objects need previous bone palette; viewmodel needs its own matrices (see pitfalls).

Resolve pass (compute, one thread per output pixel, workgroup 8x8 [S22, S24]; stage a 10x10 current-colour tile in workgroup memory so the 3x3 neighbourhood costs one fetch each):

1. Read current colour c at the pixel and its 8 neighbours from `hdr[0]` (point loads). Convert each: exposed = c * E (E = previous-frame exposure scale if the forward pass did not pre-expose), then Karis weight `t = exposed / (1 + luma(exposed))` [S1], then YCoCg:
   - `Y = R/4 + G/2 + B/4`, `Co = R/2 - B/2`, `Cg = -R/4 + G/2 - B/4`; inverse `R = Y + Co - Cg`, `G = Y + Cg`, `B = Y - Co - Cg` [inverse from S31; forward is the matching matrix, our arithmetic].
   - Inverse of the weighting: `exposed = t / (1 - luma(t))` [S1]. Clamp luma(t) < 0.999.
2. Dilated velocity: among the 3x3 depth neighbours choose the one with the nearest depth (reverse-Z: the LARGEST depth value), take its velocity [S1, S2, S3]. A 4-tap (cross or diagonal) variant is common [S3]. Cheaper: precompute a half-resolution nearest-velocity buffer in a compute pass, packing 10-bit depth in the top bits of a u32 with 22 bits of velocity so one integer `min`/`max` selects the nearest sample [S4]; skip unless the resolve is ALU-bound.
3. Reproject: `uv_hist = uv - v`. If `uv_hist` is outside [0,1], set `alpha = 1` (history invalid).
4. History fetch with Catmull-Rom, 5 bilinear taps [S3, S4] (see WGSL sketch below). Bilinear history loses sharpness every frame (numerical diffusion); Catmull-Rom is the standard cure [S3, S4]. With the 1-tap spatio-temporal variant [S4] you instead take one bilinear history sample `hm` and estimate its four neighbours as `hm + (c_neighbour - c_mid)`, then apply `m03 = x*(0.8x - 0.8)` weights per axis; measured 372 vs 978 vs 1868 estimated cycles for 1-tap, 5-tap, 9-tap on GCN [S4]. Start with 5-tap; try 1-tap if the resolve is sampler-bound.
5. Neighbourhood statistics over the 3x3 in the same YCoCg+weighted space: `mu = mean`, `sigma = sqrt(mean(x^2) - mu^2)` per channel (first two raw moments) [S2]. Variance-clip box: `[mu - gamma*sigma, mu + gamma*sigma]`, gamma = 1 as the source's typical value [S2]; "larger gamma gives more stability at the cost of ghosting; too small loses temporal integration" [S2]. Intersect with the plain min/max AABB of the 3x3 [S2].
6. Clip, not clamp [S1]: intersect the segment from the history colour to a centre (the current colour per [S2]; the neighbourhood average per [S1]; our default: current colour, A/B test against the mean) with the box, and move the history to the intersection. Clamping per channel makes colours collect in box corners [S1].
7. Blend. Base: `out = lerp(hist_clipped, cur, alpha)`. `alpha` options:
   - Fixed 0.1: 10 % current / 90 % history [S2, S3]. At steady state this is equivalent to 19 uniformly-weighted samples; after 5 frames only 2.2, after 10 frames 5.1, after 15 frames 9.8 [S3].
   - Count-in-alpha (recommended): store N in the history alpha, initialised to 1 on refresh and incremented each frame; `alpha = max(1/N, alpha_min)` [S3, "optimal variance reduction when all samples weighted equally"]; `alpha_min = 0.08 to 0.1` native, 0.06 to 0.08 for TAAU-lite (our judgement). This converges in a few frames after disocclusion or a camera cut instead of the 10+ frames the EMA needs [S3: "fast convergence after disocclusion"].
   - On a clip event where the history had to move more than some distance, reset `N = min(N, 2)`; "a soft refresh is possible by limiting alpha to a lower bound instead of 1" [S3].
8. Anti-flicker. Mechanism [S2]: a thin feature missing from the current 3x3 in one frame shrinks the box, the history gets clipped away, then it reappears: periodic reset = flicker, worst on horizontal/vertical lines because the jitter is coherent. Fixes listed by [S1]: reduce the blend factor when history is near a clip event (so one clip impulse is damped), bias toward the impulse frame; only where needed or the image goes blurry; "extremely difficult, not completely solved". Practical measure (our judgement): lerp `alpha` down by up to 50 % when `|luma(hist_raw) - luma(hist_clipped)| / (luma(hist_raw) + eps)` is large and the pixel is static (velocity under 0.25 px), and keep gamma at 1.25 for static pixels. Also reduce the cause: spatially prefilter aliasing sources (roughness/Toksvig mips, 3.8) [S2].
9. Disocclusion (needs previous depth: ping-pong or copy `depth` each frame, 9.2 MB at 1920x1200 (derived)). Convert to linear view depth (`z_lin = near / depth` for reverse-Z infinite; our arithmetic). Sample previous depth at `uv_hist` (min of a 2x2 gather). If `z_prev_lin - z_cur_lin > k * z_cur_lin` (k about 0.01 to 0.02, our judgement), history is disoccluded: set `N = 1`. FSR2 does this with a reconstructed previous depth scattered by reverse reprojection (nearest kept) and a separation threshold `MinDepthSep` from a constant `Ksep` computed in view space; the constant value was not readable [S5, S6]. On disocclusion FSR2 also drops "most" of the history and pushes a blurred new sample for smoother fill [S6].
10. Sharpen: Catmull-Rom already sharpens history [S4]; remaining softness from rectification is recovered by a post filter; Laplacian-style sharpening of TAA output is common, ideally adaptive so it never leaves the local gamut [S3]. Do this in the final fused pass: 5-tap cross, `out = c + k * (4c - n - s - e - w)/4`, `k = 0.15 to 0.35`, clamp to the 3x3 min/max (our judgement; FSR's RCAS is the polished form [S9], parameters not read).
11. Output: inverse luma weighting, divide by E, write colour and `N` to the history target (alpha). ARCHITECTURE.md names `hdr[1]` as the TAA output/history: a compute pass cannot read and write one texture; use two history textures ping-ponging, with post reading the latest (our judgement).

Reconstruction filter (native mode): the new sample is the pixel centre sample, which is a box filter; box is not stable under motion; [S1] uses a Gaussian fit to Blackman-Harris 3.3, `W(x) = exp(-2.29 x^2)`, support about 2 px, applied over the 3x3 current neighbourhood (weights by distance from the pixel centre minus jitter). Mild (blur cost) and optional; in TAAU-lite mode this IS the accumulation kernel (3.2).

#### Data layouts and formats

| resource | format | notes |
|---|---|---|
| history A/B | `Rgba16Float`, rgb = unexposed linear (or exposed, but be consistent), a = sample count N | ping-pong; storage-texture write requires `texture_storage_2d<rgba16float, write>`; sample with a linear clamp sampler |
| velocity | `Rg16Float` UV units | half float keeps about 0.05 px error at 96 px motion (derived from 11-bit mantissa) |
| prev depth | `R32Float` copy (or keep `Depth32Float` x2 and ping-pong) | read by the resolve; reverse-Z |
| bind groups | one group: cur colour, depth, velocity, prev depth, hist in, hist out, params uniform | 8 storage/sampled bindings; stay under wgpu's default per-stage binding limits (sampled textures 16, storage textures 8; unverified) |

#### Catmull-Rom 5-tap history fetch (structure from [S4]; WGSL sketch, our code)

```
// pos = uv_hist * tex_size ; center = floor(pos - 0.5) + 0.5 ; f = pos - center
// c = 0.5 gives Catmull-Rom (the slide exposes a sharpness constant /100; c=0.5 reproduces
//   the standard weights w1 = 1.5 f^3 - 2.5 f^2 + 1, checked against the formulas in [S4])
w0  = -c*f3 + 2c*f2 - c*f          w1 = (2-c)*f3 - (3-c)*f2 + 1
w2  = -(2-c)*f3 + (3-2c)*f2 + c*f  w3 = c*f3 - c*f2
w12 = w1 + w2 ;  tc12 = (center + w2 / w12) / tex_size ;  tc0 = (center - 1)/tex_size ;  tc3 = (center + 2)/tex_size
taps: (tc12.x, tc0.y) w = w12.x*w0.y   (tc0.x, tc12.y) w = w0.x*w12.y   (tc12) w = w12.x*w12.y
      (tc3.x, tc12.y)  w = w3.x*w12.y  (tc12.x, tc3.y) w = w12.x*w3.y
result = sum(w_i * tap_i) / sum(w_i)      // [S4] drops the 4 corners (9 taps -> 5) with "very similar results"
```
The count (alpha) channel must not be Catmull-Rom filtered with negative lobes: take N from the centre tap only (our judgement).

#### Cost notes (Arc 140V)

- Bandwidth-bound (section 2.3). Keep workgroups 8x8, avoid more than 16 live temporaries [S22, S24]. `Rgba16Float` filtering is free in hardware; the 5 taps hit the same cache lines.
- Full-screen triangle if you use a fragment pass instead of compute (one triangle, not a quad) [S24].
- [S6] found FSR2 memory-bound at 4K on discrete GPUs and gained 37 % L0 hit rate by splitting dispatches into 3 spatial blocks to keep working sets in cache; our 8 MB L2 [S25] holds about one 1080p RGBA16F surface, so try 2 or 3 horizontal bands if the resolve is slower than 1.5 ms (our judgement).

#### Pitfalls and how to recognise them

| symptom | cause | check |
|---|---|---|
| Whole image shimmers/vibrates at rest, edges move 1 px per frame | jitter applied to velocity or wrong sign in y; velocity uses jittered matrices | zero camera motion: velocity view must be black; flip y sign of jitter and compare |
| Static picture is soft | alpha too high, bilinear history, mip bias too weak, Gaussian reconstruction | capture 2 s static; compare to a 16x supersampled reference |
| Trailing ghost behind moving objects | velocity missing (particles, scrolling textures), clip too loose, no disocclusion test | move an object over a checker; ghost persists beyond 5 frames |
| Dark/bright halo on moving silhouettes against background | velocity not dilated (silhouette pixels take background velocity) | enable dilation; halo narrows to 1 px |
| Edges of moving objects jagged or crawling | dilation picks wrong velocity or history ignored on edges | S1: moving edges lose AA unless velocity is dilated |
| Thin lines/wires/grates flicker | rectification removed history on frames where the line missed all samples [S2, S3] | reduce flicker with count-based alpha floor, spatial prefilter, FSR2-style locks (3.2) |
| Sparkles on specular, bloom pulsing | fireflies enter history; weighting missing | luma weighting 1/(1+luma) [S1]; bloom firefly weight [S12] |
| Brightness pumps after exposure change | history stored in exposed units with a changing E | store unexposed, apply E only for weighting |
| Smearing after a camera cut or teleport | no reset | on `reset_history()` set N = 1 everywhere, `alpha = 1`; FSR2 does this with a `reset` flag [S7, S8] |
| Weapon smears against moving background | viewmodel velocity computed with world camera motion | give viewmodel its own velocity (below) |
| Blurriness during turning | resampling blur plus rectification blur [S3] | Catmull-Rom, alpha floor rises with speed, sharpening |

#### First-person viewmodel, transparents, particles, sky

- Viewmodel (own FOV and compressed depth [ARCH]): write velocity from the weapon's own `prev_model_view_proj_nj` (including the weapon's own FOV projection and sway), not from the camera matrices; camera rotation does not move the weapon on screen. Depth compression must keep it nearer than the world so the 3x3 dilation selects the weapon's velocity at its silhouette. Mark viewmodel pixels with a bit (a spare bit in the normal target or a stencil bit) so the resolve uses a smaller gamma (0.75) and `alpha_min` 0.15, i.e. a more responsive history (our judgement, analogous to UE4's responsive-AA stencil [S1]). Do not blur the weapon with DOF/motion blur from camera.
- Alpha-blended particles, decals with alpha, tracers, debug lines: translucency is a "poor fit for temporal": single history, single velocity [S1]. Options in order of preference (our judgement): (1) composite soft particles AFTER the resolve (at output resolution in the TAAU-lite path), accepting that they carry no TAA; render them half-res with a depth-aware upsample if costly; (2) keep them in `hdr[0]` and write a reactive mask (R8, 0..1, clamp max about 0.9 [S7, S8]; values well below 1 for reflective/animated surfaces [S5]) that lowers history weight; "small particles like sparks only" is the sweet spot for responsive AA [S1]. "Need greater than 0 feedback to prevent visible jittering" [S1].
- Sky and clouds: velocity target is 0 for the background [ARCH]; in the resolve, for `depth == 0` compute the velocity from the view direction with rotation-only previous/current matrices; moving clouds need their own temporal path and a larger `gamma` in the sky region (our judgement).
- Dynamic objects without correct velocity (procedural animation, scrolling textures, nearly opaque transparents) smear: "accuracy is super important; minor imprecision will streak a static image" [S1].

#### Validation checklist

- [ ] Static camera, 120 frames: mean absolute difference between consecutive resolved frames approaches 0 (rest flicker metric); plot per-pixel max over the last 60 frames; no pixel row/column pulsing.
- [ ] Jitter sign test: temporarily disable the resolve (output current frame) with jitter on: static scene must visibly shake by under 1 px; with resolve on it must be still.
- [ ] Scripted lateral strafe at 5 m/s, then stop: sharpness recovers within 8 frames; edge profile (slanted-edge) width within 1.3x of the static reference.
- [ ] Ghost test: a bright box crossing a checker texture: trail length under 2 frames after the box leaves a pixel.
- [ ] Thin geometry test (fence, cable): flicker amplitude under 10 % of contrast at rest.
- [ ] Camera cut: `reset_history()` produces no smear on the first frame.
- [ ] Cost with timers: native resolve at 1920x1200 under 1.5 ms; per-pass names stable.
- [ ] `--capture` determinism: identical output across runs with fixed jitter index and warmup (jitter index derived from the frame counter, not wall time).

### 3.2 Temporal upscaling (TAAU-lite, FSR2 concepts written from scratch)

#### What matters most in FSR2 [S5, S6], ranked for us (our judgement)

1. Jitter quality and length: N = ceil(8 n^2) Halton(2,3) [S5, S8, S10]; a bad sequence cannot be fixed downstream.
2. Accumulate at output resolution, weight new samples by a kernel of distance: `omega_s = Lanczos(beta * dist(P,S))`, `Omega = sum omega_s`, `P = sum(S * omega_s)/Omega`; `Final = alpha*P + (1-alpha)*H` with `alpha = max(Omega, 0)/tau` [S5]. `tau` is an estimate of accumulated weight, recomputed each frame from disocclusion, velocity and shading change [S5]; `beta` lowers sharpness where luminance is unstable and raises it when stable [S5, S6].
3. Disocclusion and depth clip [S5, S6]; 4. Rectification with variance/AABB from current samples only [S6]; 5. Thin-feature locks [S5, S6]; 6. Reactive and T&C masks [S5]; 7. Reversible tonemap per pixel and pre-exposure [S6]; 8. RCAS sharpening [S6, S9].
Lanczos weights: "Lanczos everywhere"; approximation OK in the upsample step but "cannot use approximation in the reprojection step: noticeable artifacts" [S5]; a LUT in a texture was slightly faster on RDNA2 [S6]. Lanczos is ALU-heavy (transcendentals: 2 ops/clk/EU for sqrt/log/exp/trig, 1 for pow/div on Xe [S22, S24]); use a 32-entry const array or a 1D R16F texture.

#### Mechanism (one compute pass, output-resolution thread)

Inputs at render resolution: colour `hdr[0]`, depth, velocity, plus last frame's output-resolution history and previous depth.
1. `p_out = (pixel + 0.5) / out_size` (UV). Render-space position: `rho = p_out * render_size - 0.5 - (jitter_render_px)` in render pixels (sign: the sample actually shaded for render pixel q lies at `q + 0.5 + j`; compute both sides in render pixel space and verify with a point-light test (checklist)).
2. Gather the 3x3 render pixels around `floor(rho + 0.5)`. For each: `d = |rho - q|` in render pixels. Weight with a Gaussian `exp(-2.29 d^2 * beta)` [S1] (cheap, no ringing) or Lanczos-2 (`sinc(d) sinc(d/2)`, clamp at 2 px) [S5]. `beta` default 1.0; raise to 1.3 (sharper) at high luminance stability and drop to 0.7 where luma varies (our judgement, per [S5] behaviour).
3. `P`, `Omega` as above. Convert samples to weighted YCoCg first (3.1 step 1).
4. Rectification box from the same 3x3 current samples (variance form [S2]); at upscaling ratios above 1.4x use gamma 1.25 to 1.5 because the 3x3 covers less of a pixel's footprint (our judgement) or enlarge the window to 5x5 with prefiltered moments [S2].
5. History: dilated velocity from the 3x3 depth around the nearest render pixel; Catmull-Rom 5-tap at output res; disocclusion test against previous depth (3.1 step 9, evaluated at render res and nearest-mapped).
6. `tau_new = min(tau_hist_after_validity + Omega, tau_cap)` where `tau_hist = N` stored in history alpha, set to 0 on disocclusion, scaled by 0.5 when velocity exceeds 0.5 px (history resampling blur), `tau_cap = N_jitter` (the sequence length; locks in FSR2 also live for one sequence [S6]). `alpha = clamp(Omega/tau_new, alpha_min, 1)`. (our synthesis of [S5, S6]; the exact FSR2 constants were not published in what we read).
7. Sharpening in the fused final pass; reactive mask as in 3.1; output inverse-weighted colour and `tau` to history.

Skip in v1: locks, luminance-instability factor. Add later if thin features (cables, grates, railings) flicker at s below 0.8; FSR2's lock rule: scan 3x3, mark pixels with luma similar to the middle pixel, create a lock when no 2x2 block of marked pixels exists; locks are reprojected each frame, die on disocclusion or when local low-frequency luminance changes [S5, S6].

#### Presets and mip bias

Our range s = 0.6 to 1.0 is 1.0x to 1.67x per axis, i.e. never beyond FSR2 "Balanced" (1.7x): FSR2 Quality 1.5x, Balanced 1.7x, Performance 2.0x, Ultra Performance 3.0x [S7]; XeSS recommends Performance only at 1440p+ and Quality-class modes at 1080p and above [S10]. Staying at or below 1.67x keeps quality high at 1920x1200 (our judgement). Mip bias: section 3.1 step 3.

#### Cost note

Dependent on bandwidth; at s = 0.7 inputs are 49 % of output pixels but the history (read, write) is full output-size Rgba16F (18 MB each). Estimate 1.4 to 2.2 ms (section 2.3). If it exceeds 2.2 ms try: history in `Rgba16Float` but count in a separate R8 (no benefit) vs. packing colour as RG11B10 + count (saves 50 % history traffic, costs precision and needs `Rg11b10Ufloat` storage-write support (unverified)); FP16 math (WGSL `enable f16;`, needs the `SHADER_F16` feature; Xe2 has double-rate FP16 per the Xe guides [S23, S24]; availability on ANV unverified).

#### Validation checklist

- [ ] s = 1.0 in TAAU-lite equals native TAA within noise (same code path sanity).
- [ ] s = 0.7 static scene: resolved sharpness at least 90 % of s = 1.0 native on a text/test-chart plane after 30 frames.
- [ ] DRS step from 1.0 to 0.8 and back: no flash, no history reset, no visible pop within 3 frames.
- [ ] Moving fine texture (grating at 45 degrees): moire stable, no crawling.
- [ ] Jitter sign test with a single bright texel: accumulates to a centred blob, not an offset one.

### 3.3 Dynamic resolution scaling

Measurement. GPU pass timing exists with a 4-slot readback ring [README]. A mapped readback of frame N is available 2 to 3 frames later, so the controller acts on a stale signal; the loop must be slow enough not to chase it. Convert with `Queue::get_timestamp_period` (ns per tick; returns 0 if timestamps are unsupported; do not assume 1.0 on native [S37]). Use GPU time from the first to the last timestamp in the frame, excluding present/vsync wait [S26: "GPU inner frame time"]; Binks averaged that with wall-clock frame time and ignored wall times far above GPU time as CPU hitches (window mode change) [S26].

Controller (our judgement, informed by [S26]; no source gives step sizes or thresholds):
- Signal `t`: EMA of GPU ms, alpha 0.2 (about 5 frames), plus a short peak tracker `p = max(last 8 frames)`.
- Target `T = 0.88 * period` (14.6 ms at 60 Hz). Keep a dead band: act only if `t > T` (down) or `t < 0.80 * T` for 45 consecutive frames (up).
- Pixel-bound model: `t(s) = F + P * s^2`, where P = sum of per-pass GPU ms for passes that scale with pixels (prepass, forward, sky, SSAO, TAA input side), F = the rest (shadows, fixed-size post). Choose `s_new = s * sqrt(max(T - F, 0.5 * P) / P)`; quantise to 0.05; clamp [s_min, 1.0]. Do not trust the model beyond 2 steps; apply max 0.1 down per decision, 0.05 up.
- Down fast, up slow: allow a down-step every 6 frames (0.1 s), an up-step at most every 90 frames (1.5 s) and never within 3 s of a down-step (prevents oscillation between two scales). A single frame above 1.25 x period counts as a spike only if `t` also rises; ignore the first 60 frames after load/preset change/shader compile.
- Resizing targets: do not reallocate on every step. Options (our judgement): (a) pre-create render target sets at the 5 to 9 quantised scales lazily and keep them (memory: each set at 1.0 is roughly 100 MB at 1920x1200: hdr Rgba16F 18 MB x2, depth 9, normal 9, velocity 9, plus AO); (b) allocate at the maximum scale and render into a viewport/scissor sub-rectangle as Binks did [S26], which needs UV scale and clamp (to avoid leaks at the right and bottom edge) in every pass that reads these targets and a partial clear; LoadOp::Clear clears the whole attachment, which on Intel is a fast clear and cheap [S24], so a full clear is acceptable. (a) fits the existing "targets.rs rebuilds on scale change" design; start with (a) with a 1 s minimum between rebuilds.
- Aspect ratio and UI: derive from the viewport, UI at native resolution [S26].
- Upscaler interaction: TAAU-lite history lives at output resolution so a scale change needs nothing except the new jitter length; native-TAA history at render resolution must be resampled when s changes: sample history by UV (resolution independent) with bicubic and set `N = min(N, 4)` for the frame (our judgement).
- Texture mip bias and POM/LOD quality follow s (bias formula 3.1.3).
- Power: reducing resolution under vsync cut package power to about 0.7x at half resolution [S26]; on battery lower `T` and `s_max` (our judgement).
- Expose the controller state in the F3 overlay: s, F, P, t, T, last decision reason.

Validation:
- [ ] Scripted bench with a heavy room: s converges within 2 s and holds with fewer than 1 change per 3 s in steady state.
- [ ] Oscillation test: constant load slightly above the knee; s must not flip-flop more than once per 10 s.
- [ ] No hitch above 5 ms when a quantised scale changes (log frame times around changes).
- [ ] `--bench` reports `render_scale` histogram and time-in-scale.

### 3.4 Bloom (CoD:AW downsample/upsample chain)

Mechanism [S11, S12]:
1. Source: the TAA-resolved HDR image (so bloom sees an anti-aliased, stable input; TAA is the firewall before spatial post [S1]). No threshold: with HDR/PBR "no threshold needed" [S11, S12]; a soft threshold "will not lead to photo-realistic results" [S12].
2. Downsample chain, each mip half the previous, stop before 1x1; 5 or 6 mips (6 at 1920x1200: 960x600, 480x300, 240x150, 120x75, 60x38, 30x19) [S12]. Filter: 13 taps around texel e: corners at +-2 texels (a, c, g, i), edge midpoints at +-2 (b, d, f, h), inner diagonals at +-1 (j, k, l, m):
   `down = e*0.125 + (a+c+g+i)*0.03125 + (b+d+f+h)*0.0625 + (j+k+l+m)*0.125` (weights sum to 1; 13 bilinear fetches cover 36 texels) [S12]. The 13 taps with bilinear filtering are what makes the pyramid stable under motion [S11].
3. First downsample only (mip 0 to 1): Karis average to kill fireflies. Five groups: `g0 = (a+b+d+e)*(0.125/4)`, `g1 = (b+c+e+f)*(0.125/4)`, `g2 = (d+e+g+h)*(0.125/4)`, `g3 = (e+f+h+i)*(0.125/4)`, `g4 = (j+k+l+m)*(0.5/4)`; each group multiplied by `1/(1 + luma)` where luma is computed from sRGB-ish (`pow(c, 1/2.2)`) with Rec.709 weights times 0.25 [S12]; [S11] weights by `1/(1+luma)` and renormalises by summed weights. Clamp the first downsample result to at least 0.0001 to prevent "black box" propagation [S12].
4. Upsample: 3x3 tent, `up = (e*4 + (b+d+f+h)*2 + (a+c+g+i)) / 16`, taps offset by a radius in UV (default about 0.005 [S12], fixed in UV so it scales with mip size); progressive from the smallest mip up, each result ADDED into the next-larger mip (additive blend, no copy) [S12]. The author of [S11] notes in comments that blurring each mip before adding it is more stable and faster than the slide formula, and that the radius is a fixed UV size rather than pixels.
5. Composite (energy conserving): `color = lerp(scene, bloom, strength)`, strength 0.04 default, useful range 0.03 to 0.15 [S11, S12]. Because it is a lerp, total energy is preserved (scene is attenuated by the same amount bloom adds). Exposure after bloom is equivalent [S11].
6. Optional lens dirt: `bloom_total + bloom_total * dirt_mask`, with intensity default 20 [S12]; keep optional (it is cartoon-adjacent if overdone; our judgement).

Formats and cost: `Rg11b10Ufloat` for mips (S12 uses R11G11B10F) if wgpu's renderable-RG11B10 feature is available on ANV (unverified; fallback `Rgba16Float`, which doubles chain traffic). Total chain traffic is dominated by mip 0 read (the full-res image) and mip 1 write: 18 MB + 2.3 MB at output res (derived). Estimate 0.3 to 0.5 ms at 1920x1200 (our judgement); use compute or fragment passes at 8x8; combine the last 3 tiny mips in one dispatch if pass-count overhead (barriers [S24]) shows up.

Pitfalls: pulsing/flickering dots = Karis average missing or applied on more than the first mip; black squares = zero after first mip; bloom too wide on small mips = radius defined in pixels instead of UV; bloom changes with render scale = chain built from render-resolution input (build from the output-resolution resolve); washed image = strength above 0.1. Validation: [ ] a single very bright texel produces a smooth radial falloff with no square; [ ] energy: mean luminance of frame with bloom within 1 % of without (strength small); [ ] no fireflies when 1 px specular glints pass over; [ ] timing under 0.5 ms.

### 3.5 Exposure and display transform

#### 3.5.1 Units and auto exposure

Definitions [S19]: `EV100 = log2(L_avg * S / K)` with ISO S = 100 and meter constant K = 12.5; luminance `L = 2^EV100 * K/100 = 2^(EV100 - 3)` cd/m2. Table (K=12.5) EV100 -4..16 maps to 0.008, 0.016, 0.031, 0.063, 0.125, 0.25, 0.5, 1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192 [S19]. Exposure scale applied to scene colour [S19, listing 28]: `max_lum = 1.2 * 2^EV100`, `exposure = 1 / max_lum` (78/(100*0.65) = 1.2 from the saturation-based sensitivity with S=100 and q=0.65; mid grey ends up at 12.7 %, 18 % / sqrt 2, leaving half a stop for highlights). Exposure compensation: `EV100 = EV100 - EC` [S19 eq. 68]. [S8] (FSR2) gives the same chain: `exposure_iso100 = log2(L_avg*100/12.5)`, `L_max = (78/(0.65*100)) * 2^EV`, `exposure = 1/L_max`.

Pre-exposure [S19]: multiply the lighting by the exposure scale in the forward epilogue, using the previous frame's exposure (or a fixed value), because Float16 has about 30 stops [S19 quotes 6.55e4/6.1e-5]; pitfalls: quick camera moves, teleport and first frame (acceptable as "eye adaptation") [S19]. For us (our judgement): pre-expose in the forward epilogue; the resolve, bloom, exposure estimator all see exposed values; the final pass multiplies by `E_now / E_prev` (one scalar) to correct for the one-frame lag. Emissive surfaces: to ensure bloom at all exposures express emissive in EV-relative units [S19 listing 29 idea].

#### 3.5.2 Metering and adaptation

Histogram method [S20]: compute pass 1, 16x16 workgroup, 256 bins; bin 0 collects luminance below 0.005; other bins `uint(logLum_normalised * 254 + 1)`, with `logLum_normalised = clamp((log2(L) - minLogLum) / logLumRange, 0, 1)`; Rec.709-ish luminance `dot(c, (0.2125, 0.7154, 0.0721))`; workgroup-shared histogram then atomics into the global one. Pass 2, 256 threads: weighted sum `count[i] * i`, bin 0 excluded from the pixel count, `avg = exp2((weighted_avg_bin - 1)/254 * range + minLogLum)`; zero the histogram for the next frame; use an execution barrier plus group-memory barrier (`workgroupBarrier()` in WGSL) [S20: the author fixed a sync bug]. The article does not give min/range values or metering weights.
Our parameters (our judgement): `minLogLum = -8`, `range = 16` (EV about 2^-8 to 2^8 in scene-linear exposed units), sample the 480x300 mip (or a 1/4-res buffer; about 144 k pixels), apply a centre-weighted mask (Gaussian, sigma 0.35 of half-height, edges at 0.5 weight) and drop the lowest 10 % and highest 5 % of the pixel mass before averaging so a bright sun disc or black viewmodel does not dominate; exclude viewmodel pixels (stencil bit).
Adaptation (our judgement): smooth in EV: `ev = ev + (ev_target - ev) * (1 - exp(-dt / tau))` with `tau = 0.25 s` when the scene got brighter (exposure must fall; the eye adapts to light quickly) and `tau = 0.7 s` when it got darker (exposure rises); clamp EV rate to 3 EV/s; clamp EV to [min,max] set per level (indoor 6 to 9, daylight 12 to 15 EV100 with the K=12.5 table above) so the sun never turns a night room white. [S20] states only exponential smoothing with a time coefficient.
Exposure compensation curve (our judgement): `EC = a + b * clamp(ev_scene_key, ...)`, start with EC = +0.0 and add a small positive bias (+0.3 EV) in bright daylight scenes so skies keep their gradient; golden hour tends to want -0.3 EV to keep sun-lit orange from clipping early. Art-direct after the tonemapper is chosen.
Cost: reduction of 144 k pixels into 256 bins, under 0.1 ms (our judgement); FSR2's single-pass downsample exposure measured 17 us at 1080p on a discrete GPU [S6].

#### 3.5.3 Tonemappers: formulas and verdict

All operate on exposed linear Rec.709 (sRGB primaries), output display-linear then sRGB OETF.

(a) Khronos PBR Neutral [S13]. `F90 = 0.04`, `Ks = 0.8 - F90 = 0.76`, `Kd = 0.15`. `x = min(R,G,B)`; `f = x - x^2/(4*F90)` if `x <= 2*F90` else `F90`; `p = max(R-f, G-f, B-f)`; `pn = 1 - (1-Ks)^2/(p + 1 - 2*Ks)`; `g = 1/(Kd*(p - pn) + 1)`; if `p <= Ks`: `out = c - f`; else `out = (c - f) * (pn/p) * g + pn * (1 - g)` (per channel, third term uses [pn,pn,pn]). Properties [S13]: for channels between 0.08 and 0.8 the output is `c - F90` exactly (base colours preserved); no hue shift (changes stay in the plane of the colour and the white axis); continuous derivatives; analytically invertible; no gamut mapping; output in [0,1]. It adds no filmic contrast and no highlight roll-off beyond compression above 0.76. Good as the "colour-accurate/product" mode.

(b) AgX (three.js port [S14]). Steps in order: `c *= exposure`; `c = LINEAR_SRGB_TO_REC2020 * c`; `c = InsetMatrix * c`; `c = max(c, 1e-10)`; `c = log2(c)`; `c = clamp((c - MinEv)/(MaxEv - MinEv), 0, 1)` with `MinEv = -12.47393`, `MaxEv = 4.026069` (= log2(2^-10 * 0.18), log2(2^6.5 * 0.18)); sigmoid `y = 15.5x^6 - 40.14x^5 + 31.96x^4 - 6.868x^3 + 0.4298x^2 + 0.1191x - 0.00232` (per channel); `c = OutsetMatrix * c`; `c = pow(max(c, 0), 2.2)`; `c = REC2020_TO_LINEAR_SRGB * c`; clamp 0..1 [S14]. Matrices as written in [S14] (GLSL/WGSL column constructors read the same way):
   `Inset = mat3(vec3(0.856627153315983, 0.137318972929847, 0.11189821299995), vec3(0.0951212405381588, 0.761241990602591, 0.0767994186031903), vec3(0.0482516061458583, 0.101439036467562, 0.811302368396859))`
   `Outset = mat3(vec3(1.1271005818144368, -0.1413297634984383, -0.14132976349843826), vec3(-0.11060664309660323, 1.157823702216272, -0.11060664309660294), vec3(-0.016493938717834573, -0.016493938717834257, 1.2519364065950405))`
   The sRGB<->Rec.2020 matrices were not in the fetched excerpt: derive them from the primaries and D65 white point in Rust at startup (or invert one numerically) and assert `M_inv * M == I` (unverified constants if copied from memory). The three.js version applies no "look" (slope/power/saturation commented out) [S14], so the plain AgX is low contrast and desaturated in highlights; add contrast and saturation in the grading step (3.5.4). Note the `pow(x, 2.2)` step: output of the sigmoid is display-encoded gamma 2.2; subsequent sRGB OETF then re-encodes (a mild mismatch with piecewise sRGB, inherent in the port).

(c) ACES. Hill fit [S16, S14]: `c *= exposure/0.6` (three.js) ; `c = ACESInput * c`; `c = (c*(c + 0.0245786) - 0.000090537) / (c*(0.983729*c + 0.4329510) + 0.238081)`; `c = ACESOutput * c`; clamp. `ACESInput` rows `[0.59719 0.35458 0.04823; 0.07600 0.90834 0.01566; 0.02840 0.13383 0.83777]`, `ACESOutput` rows `[1.60475 -0.53108 -0.07367; -0.10208 1.10813 -0.00605; -0.00327 -0.07276 1.07602]` [S16] (in [S14] the same numbers appear as column-major mat3). Narkowicz fit [S15]: `clamp(x*(2.51x + 0.03)/(x*(2.43x + 0.59) + 0.14), 0, 1)`, max fit error 0.0138, "oversaturates bright pixels" and is a luminance-only-style fit; multiply input by 0.6 for the original ACES exposure [S15].

(d) Hable/Uncharted 2 [S16]: `partial(x) = ((x*(0.15x + 0.10*0.50) + 0.20*0.02) / (x*(0.15x + 0.50) + 0.20*0.30)) - 0.02/0.30`; `out = partial(2.0 * x) / partial(11.2)` (exposure bias 2.0, white 11.2). Piecewise power curve (build your own) [S17]: three power segments (toe, linear slope 1, shoulder) joined at (x0,y0), (x1,y1), white W; parameters and suggested starting point: toeStrength 0.5, toeLength 0.5, shoulderStrength 2.0 (stops), shoulderLength 0.5, shoulderAngle 1.0; toe `B = m*x0/y0`, `lnA = ln(y0) - B ln(x0)`; shoulder is the toe flipped; extend past W by overshoot and rescale; closed-form, invertible, bakeable to a LUT [S17].

(e) Tony McMapface [S18]: LUT-based, "intentionally boring": no contrast or saturation boost, stays close to the input where no compression is needed, Reinhard-like luminance compression, hue-preserving except a deliberate Bezold-Brucke shift, selective highlight desaturation to avoid posterisation; output linear (apply the sRGB OETF yourself); Apache-2.0 or MIT. LUT dimensions and input encoding were NOT in the README we read; obtain from the repo before adopting (unverified: commonly a 48^3 LUT sampled with a log-ish shaper).

(f) Uchimura (Gran Turismo) not read.

Verdict for a neutral, filmic, non-oversaturated golden-hour image (our judgement): default AgX [S14] plus a modest grading contrast and saturation lift in display space; offer Khronos Neutral [S13] as the "faithful colours" option and as the regression reference. Avoid the Narkowicz fit (oversaturates oranges [S15]) and keep Hill ACES only as a stylised option (strong contrast, hue skews). Implement all as WGSL functions in one include with a runtime `u32` selector in the settings uniform; verify against the reference values with a CPU test (a ramp 0 to 16 in 0.5 EV steps, a saturated orange (1, 0.35, 0.05) x {0.1, 1, 4, 16}, neutral grey 0.18 mapped near 0.46 to 0.5 sRGB for AgX is plausible but unmeasured). Check on the real golden-hour capture: sun-lit orange wall must not turn yellow or neon (Hill/Narkowicz tend to), shadows must not go blue-purple.

#### 3.5.4 Grading, vignette, grain, CA, dither

Pipeline in the fused final pass (our judgement; each step small):
1. Sharpen (3.1.10) on linear HDR; bloom add (lerp); exposure scale; chromatic aberration (sample R and B with a radial offset of at most 0.5 px at the centre rising to 1.0 to 1.5 px at corners; cost 2 extra fetches); vignette multiply in linear before the tonemap (`1 - k * smoothstep(0.4, 1.2, r^2)`, k about 0.12 to 0.25, i.e. under 0.4 EV at corners).
2. Display transform (3.5.3).
3. Grade in display-referred, gamma-encoded space: ASC-CDL style `c' = (c*slope + offset)^power` per channel, then saturation `c'' = luma + (c' - luma)*sat`; lift/gamma/gain mapping: `c = pow(clamp(c*gain + lift*(1 - c), 0, 1), 1/gamma)`; split toning: `shadow_tint * (1 - smoothstep(0.0, 0.5, luma)) + highlight_tint * smoothstep(0.5, 1.0, luma)` mixed with strength under 0.15 (standard, unverified as a source; ranges are our judgement). Keep all defaults at identity except a subtle S-curve if AgX looks flat.
4. 3D LUT in code (optional, for external grading or hot-reload presets): N = 32 (`Rgba8Unorm` or `Rgb10a2Unorm`, 3D texture, trilinear). Build: for each texel (r,g,b) in [0,1]^3 decode through a shaper that mirrors AgX's log encoding (`x = 2^(v*(MaxEv-MinEv)+MinEv)`, so the LUT covers about 16.5 stops) then run the full tonemap+grade on the CPU or in a one-off compute pass; sample with `uv = rgb_shaped * (N-1)/N + 0.5/N` [standard practice; our judgement]. Only worth it if grading becomes data-driven; otherwise the analytic path avoids an extra memory stream.
5. Film grain: add to the display-referred value before dithering, amplitude 0.01 to 0.02 (about 2.5 to 5 levels of 255), monochrome, luma-dependent (strongest in midtones), animated per frame; apply after upscaling so the upscaler does not amplify it [S9].
6. Dither to 8 bits [S21]: add triangular-distribution noise of amplitude +-1 LSB (1/255) in the sRGB-encoded value just before quantisation. Noise source: interleaved gradient noise `fract(52.9829189 * fract(0.06711056*x + 0.00583715*y))` (cheap, some hatching) or a 64x64 blue-noise tile (better, costs a texture fetch); avoid ordered Bayer; white noise as reference only [S21]. Triangular noise near pure black/white can clip and bias the result (offset the input slightly, from a reader comment in [S21]). To make TPDF from one uniform u: `n = u*2 - 1; t = sign(n)*(1 - sqrt(1 - abs(n)))` (standard remap; our judgement). When the target is `*Srgb`, the hardware encodes: then dither in linear is wrong; the post pipelines per ARCHITECTURE already branch on format: dither AFTER the manual OETF only for non-sRGB targets; for `Rgba8UnormSrgb` offscreen captures add noise amplitude scaled by the local sRGB derivative or write the OETF manually into an `Rgba8Unorm` view (our judgement).

Pitfalls: banding in dark sky gradients (no dither or dither before OETF); grain crawling after TAA (grain after TAA, not in the history); vignette too strong (blocks exposure metering: exclude from metering); LUT shaper clipping above 6.5 stops (use AgX range). Validation: [ ] a 0..1 black-to-white gradient shows no visible bands at 8 bit; [ ] a 16-step grey ramp passes monotonic; [ ] golden-hour capture A/B against Neutral; [ ] pre-grade identity: all grade controls at defaults reproduce the plain tonemap bit-exactly (except dither).

### 3.6 Optional cinematic effects

Motion blur (tile-based, plausible): split the image into r x r tiles where r = the maximum blur radius in pixels; per-tile max of per-pixel velocity (two separable passes are cheaper); 1-ring neighbour max gives the dominant velocity per tile; blur samples are taken along that direction with depth-aware weights that handle "a distant pixel blurring over this one" and "transparency of this pixel from its own motion" [S34]. The newer filter samples along a second direction (the pixel's own velocity), splits samples by local velocity variance, and weights by deviation from the blur direction, costing about 3 ms at 1280x720 on a GeForce GTX 480 [S34] (2010 hardware, so only an order-of-magnitude reference). CoD:AW used tile-max velocity with a scatter-style decision (`SpreadCmp`) and removed camera-rotation blur because neighbouring objects with orthogonal velocities caused problems [S11]. Our recommendation (our judgement): camera-only blur is cheap and stable (reconstruct velocity from depth), per-object blur needs tile max; default OFF in all presets (FPS players dislike it, and it adds one to three passes); if shipped, apply AFTER TAA at output resolution, max radius about 2.5 % of image height, 8 to 12 taps, estimated 0.4 to 0.8 ms; velocity target already exists. TAA interplay: INSIDE fades TAA to motion-blurred pixels at high velocity to hide ghosting [S3].
Depth of field for ADS: scatter-as-gather with tile-max CoC, near/far classification and alpha-aware upscaling of a half-resolution result [S11]; for a viewmodel in focus the weapon is the focus plane; estimated 0.5 to 0.9 ms at half-res (our judgement); defer until shadows/AO/clouds are in and the budget is known. Both effects are "firewall-after-TAA" passes [S1].

### 3.7 Performance on Intel integrated graphics

What the vendor guides say (Gen11 [S22], Xe-LP [S23], Xe-HPG [S24]; Xe2 has no dedicated guide, so treat these as a proxy with the architecture changes in [S25]):

Memory and render targets
- Use as few render targets as possible and combine them; avoid extra channels or precision you do not need [S22-S24]. Our prepass writes normal + velocity + depth, then forward writes Rgba16F: consider octahedral normal + roughness in `Rgb10a2Unorm` or `Rgba8Unorm`, and velocity only for dynamic objects (static camera-motion reconstructed in the resolve from depth [S3 eq. 1: `p_prev = M_prev * M_cur^-1 * p_cur`]) (our judgement).
- Depth-only format (D32) if stencil is unused; depth and stencil are stored separately on Gen11/Xe-LP; copy them only when needed [S22, S23]. We use `Depth32Float`: good.
- Fast clears: clear values (0,0,0,0) or (1,1,1,1); in Vulkan use `LOAD_OP_CLEAR` and not `vkCmdClearColorImage`; `STORE_OP_DONT_CARE` where results are not needed after the pass [S23, S24]. In wgpu: `LoadOp::Clear(0 or 1 values)`, `StoreOp::Discard` for MSAA/depth you do not read later (depth after the prepass IS read, so Store).
- Never set UAV/storage usage flags on textures that are not written as storage: it can disable compression [S22-S24]. Concretely: only the history/bloom/AO textures that compute writes need `STORAGE_BINDING`; hdr[0], depth, velocity, normal must be render-attachment + texture-binding only.
- Create resources in the state they are first used (Vulkan layout UNDEFINED-to-use costs a Hi-Z resolve otherwise) [S23, S24] (wgpu handles layouts; do not create then copy needlessly).
- Cache line 64 B: have compute threads write contiguous 64 B (a 4x2 pixel group at 8 B per pixel) [S22, S23].

Sampler and shading
- `sample_d` (explicit gradients) runs at one quarter throughput; prefer `sample_l` unless anisotropic filtering needs the gradients [S22-S24]. In WGSL `textureSampleGrad` maps to the gradient form; `textureSampleLevel` to the LOD form (the mapping is our inference). POM loops sample inside non-uniform control flow, so they typically use Grad or Level: compute the LOD ONCE from the base UV derivatives before the loop and use `textureSampleLevel` inside (our judgement).
- Avoid anisotropic filtering on sRGB textures [S22-S24]: our albedo arrays are almost certainly sRGB with 16x aniso: test (a) aniso 8 on albedo vs 16, (b) aniso on normal/ORM only with albedo at trilinear + sharpening, (c) BC compressed albedo (fewer bytes per texel makes aniso cheap). "With VRS aniso is often unnecessary" [S22-S24] does not apply (no VRS in wgpu).
- Avoid dependent texture reads and flow control on sample results [S22-S24]: POM is exactly this chain and each step waits for a >400 ns DRAM miss on a cache miss [S25]; cut steps, use a BC4 height map (0.5 B/texel, well cached), and fade POM out by distance and angle.
- Instruction costs per Vector Engine per clock: fma/mul/add/min/max/cmp 8 ops, 1 cycle; inv/sqrt/rsqrt/log/exp/trig 2 ops, 4 cycles; pow and fdiv 1 op, 8 cycles [S24]: avoid `pow` in per-light loops (use exp2/log2 once, or precomputed tables), use `inverseSqrt`.
- Register pressure: keep 16 or fewer temporaries; check spills [S22-S24]. The 56-light loop with PBR and POM likely spills; split into a lighting function with small live state, or cluster to ~6 lights/pixel.
- Branches: flatten small ones, branch for extended math and sampling [S24]; Xe2 branch-divergence penalties vanish once groups of 32 threads take the same path [S25].
- Use FP16 where precision allows [S23, S24] (Xe-HPG/Xe-LP double rate FP16); WGSL `f16` needs a feature flag (unverified on ANV).
- Compute: 8x8 groups default, 16x16 if memory patterns favour it, avoid 256+ thread groups, multiples of 32 [S22-S24]; Xe-LP SLM budget under 73 B per lane [S23]; Gen11 cannot run 3D and compute concurrently so async compute does not help: batch compute passes [S22].
- Geometry: vertex fetch 8 attributes/clk, 2 vertices/clk on Xe-LP; "keep primitive-to-pixel ratio below 1:4"; output only needed attributes; position in its own SoA stream; LOD plus CPU occlusion culling [S23, S24]. At 1920x1200 (2.3 Mpx) 1:4 means about 0.58 M visible triangles; we draw 1.9 M (about 3.3x over, derived). Xe2 improved the geometry engine (3x vertex fetch per the Battlemage coverage, unverified) but with 8 Xe cores at about 1.95 GHz [S25] and shadow cascades yet to come, assume triangle count will become THE limiter once shadows add 3 to 4 more geometry passes.
- MSAA: guides recommend TAA/CMAA2 over MSAA on these parts [S22-S24]; our forward renderer with 56 lights per pixel should not use MSAA.
- Tiling: Gen11/Xe-LP have tile-based rendering options that reduce external traffic for bandwidth-limited passes: end render passes with DONT_CARE stores, avoid read-after-write hazards inside a pass, use only trilist/tristrip, avoid tessellation/geometry/compute in those passes [S22, S23]. The Arc 140V is "Render Slices with rasteriser and ROPs" [S25]; whether the driver uses tiling on Xe2 is unknown (gap).
- Barriers: each causes a cache flush or stall; batch, prefer implicit render pass barriers, avoid barrier-only command buffers [S22-S24]. In wgpu every pass boundary with a changed resource usage emits a barrier: fuse small passes (bloom last mips; final tonemap + grade + sharpen + CA + dither in one pass); aim for under about 25 passes per frame (our judgement, count with the timer names).
- Vulkan: use optimal layouts, primary command buffers, `ONE_TIME_SUBMIT`, push constants for high-frequency data; leave one CPU thread free; create PSOs on several threads; do not disable background shader optimisation [S22-S24].

wgpu/Vulkan specifics (our judgement unless tagged)
- Pipeline creation stutter: create every pipeline (all formats, all variants) at load; use `wgpu::PipelineCache` if the Vulkan backend exposes it (unverified in wgpu 31) and persist it on disk; warm up with a dummy draw of each pipeline during the loading screen; Intel recommends against disabling background shader optimisation [S24].
- Bind group changes: keep the per-frame bind group count per pass to 3 to 4; material arrays already avoid per-material binds; dynamic offsets for per-draw data or a storage buffer indexed by instance id.
- Buffer uploads: one `write_buffer` per frame for globals and one for the instance buffer (0.35 ms CPU measured); avoid mapping per draw.
- Present modes [S37]: `Fifo` is the only guaranteed mode; `Mailbox` is listed as supported on Wayland+Vulkan; Mesa 24.3 added Wayland FIFO using commit-timing/FIFO protocols; FIFO on Wayland costs about one frame more latency in one forum report [S37]. Recommendation: default `AutoVsync`; set `desired_maximum_frame_latency` to 1 or 2 (unverified field name in wgpu 31); offer a Mailbox/uncapped option for latency testing; hold the 16.6 ms cadence with DRS rather than accepting 45 fps judder.
- Timestamps: `Queue::get_timestamp_period` converts ticks to ns; zero means unsupported [S37]; request `TIMESTAMP_QUERY` (and `TIMESTAMP_QUERY_INSIDE_PASSES` if writing between draws) (unverified exact flag names).
- Half-resolution techniques (our judgement): GTAO, clouds, volumetric fog and soft-particle composites at half or quarter resolution with a depth-aware (bilateral) upsample: for each full-res pixel take the 4 nearest low-res samples and weight by `1/(eps + |z_full - z_low_i|)` (also normal similarity for AO), falling back to nearest-depth sample at edges; temporal accumulation of the low-res result hides noise since the TAA already jitters. Expected: 3 to 4x cheaper than full res for those passes.
- Depth prepass value: with forward shading at 10 ms driven by 56 lights, POM and aniso, the prepass (1.8 ms) guarantees one shade per pixel and gives AO/TAA/velocity inputs: keep it. It is a candidate for vertex-bound behaviour (see section 4 item 5 for the test).
- When is 16-step POM too much (our judgement): any time the texture footprint exceeds one 4x4 block of cache lines per step: cache-missing dependent reads on a >400 ns DRAM path [S25]. Budget guide: POM <= 1.5 ms total in High; use 8 steps + 1 binary/secant refinement beyond 3 m, fade out beyond about 10 m, scale steps with `|N.V|`.

### 3.8 Texture compression written from scratch

#### 3.8.1 Which format for what [S29, S32]

| data | format | bits per texel | notes |
|---|---|---|---|
| albedo (sRGB) | BC7 (8 bpp) for hero surfaces; BC1 (4 bpp) acceptable for noisy/natural albedo | 8 or 4 | BC1 bands on smooth gradients and tints green; BC7 "large improvement" on gradients [S29] |
| tangent normal | BC5 (two BC4 blocks, X and Y; reconstruct Z = sqrt(1 - x^2 - y^2)) | 8 | clearly better than DXT1/DXT5nm for normals [S32, S29] |
| ORM (occlusion, roughness, metallic) | BC7 linear (or BC1 if channels are smooth) | 8 | three unrelated channels fail in BC1/BC4 [S29] |
| height (POM) | BC4 | 4 | "much better for grayscale at the same size than BC1" [S29]; separate small texture speeds the POM loop |
| HDR (probes) | BC6H | 8 | [S29] |
| avoid | BC2; DXT5nm unless BC5 unavailable | | [S29, S32] |

Memory (derived): RGBA8 1024^2 with mips = 5.6 MB per map; BC7/BC5 = 1.4 MB (4x smaller); BC1/BC4 = 0.7 MB (8x). 93 maps at 1024: about 0.52 GB uncompressed (user measured about 0.8 GB incl. detail layer) becomes roughly 0.13 GB (BC7 everywhere) or about 0.10 GB (mix). wgpu: request `Features::TEXTURE_COMPRESSION_BC`; formats `Bc1RgbaUnormSrgb`, `Bc7RgbaUnormSrgb`, `Bc5RgUnorm`, `Bc4RUnorm`, `Bc7RgbaUnorm`; base level dimensions must be multiples of 4 (names and constraint unverified in wgpu 31).
Bandwidth/sampling win: the Intel guides tell you to use BC1-BC7 for larger textures "to improve bandwidth and sampling locality" [S22-S24]; expected forward-pass gain 1 to 2.5 ms of the 10 ms (our judgement; test by compressing albedo first and measuring).

#### 3.8.2 Block formats

BC1 (8 B / 4x4) [S29, S30]: `c0, c1` as 16-bit 5:6:5, then 32 bits of 2-bit indices, row-major, pixel 0 in the lowest bits. If `c0 > c1` (as 16-bit integers): palette `c0, c1, (2c0 + c1)/3, (c0 + 2c1)/3`. Else: `c0, c1, (c0 + c1)/2, transparent black`. Real-time encoder [S30]: compute the bounding box of the 16 RGB values; inset each corner by `(max - min) >> 4` (1/16 of the range) toward the box centre (lowers error when most colours are inside the box); quantise to 5:6:5 with rounding that replicates high bits into low bits so the decoded endpoint matches; choose the endpoint order so that `c0 > c1`; for each pixel pick the closest of the 4 palette entries (compare scalar projection onto the diagonal for speed, or full distance). [S30] measured this as much faster than squish/nVidia tools at a modest quality loss; better quality: range fit with PCA-derived axis; best (offline): cluster fit (squish) which iterates index assignments and solves least squares for endpoints [S30 mentions Squish/Compressonator as high quality but offline; algorithm detail from our knowledge, unverified]. Offline we do not care about speed: use cluster fit for albedo and mips.

BC4 (8 B) [S29, S30]: `r0, r1` 8-bit endpoints, 16 x 3-bit indices (48 bits). If `r0 > r1`: 8 values `r0, r1, ((6r0 + 1r1)/7, (5r0+2r1)/7, ..., (1r0+6r1)/7)`; else 6 interpolants plus 0 and 255. Encoder: endpoints = min/max (with a 1/16 inset, as in [S30] alpha block); refine by testing 2 to 3 nearby endpoint pairs; exhaustive pair search over r0, r1 +-2 is cheap offline. BC5 = two independent BC4 blocks (X then Y) [S29].

BC7 (16 B, 8 modes) [S29, S33]: mode in the leading bits of the block; modes differ in subset count (1 to 3, with partition tables), endpoint precision, p-bits, index precision, and whether alpha is separate. The practical encoder is bc7enc16: only mode 6 (single subset, 7777.1 RGBA endpoints with per-endpoint p-bit, 4-bit indices; good for smooth blocks) and mode 1 (two subsets, 64 partitions, 3-bit indices; for complex blocks) [S33]. Quality: bc7enc16 with 64 partitions reached 50.0 dB (perceptual luma PSNR) at 122.6 s versus ispc_texcomp "slow" 48.6 dB at 355 s on a 31-image set; its fastest setting (no partitions) 48.4 dB in 8.9 s [S33]. Rich's later bc7enc_rdo and bc7e are better [S33]. Exact bit layouts, partition tables, anchor-index rules: read the Microsoft/Khronos spec (NOT READ). Practical plan: offline texture builder in Rust that either links a known encoder or implements modes 1 and 6 following the bc7enc16 design; mode 6 alone gives visible block artifacts [S33].

YCoCg-DXT5 (our tier for 8 bpp albedo if BC7 is too slow to encode): store CoCg in the 5:6:5 colour endpoints, Y in the alpha block; fragment decode `R = Y + Co - Cg, G = Y + Cg, B = Y - Co - Cg` after subtracting `0.5*256/255` from Co, Cg; optional per-block scale (1, 2, 4) stored in the third channel, decode `scale = z*(255/8) + 1`; claims "no noticeable loss" at 4:1 and better than 4:2:0 JPEG at highest quality [S31]. For us BC7 is simpler to sample (no decode ALU) and similar bytes.

Quality expectations (our judgement): BC7 albedo about 45 to 50 dB PSNR (per [S33] range for the encoder on photos), BC5 normal angular error under about 1 degree typical, BC1 albedo visibly blocky on smooth gradients only; keep 4:1 or better on hero materials; verify by comparing a screenshot pair and a per-texture PSNR table at bake time.

#### 3.8.3 Mip generation details (our judgement unless tagged)

1. sRGB albedo: decode to linear (exact sRGB EOTF), filter in linear with a Kaiser or at least a box 2x2 (per level, not from level 0 to avoid aliasing at a distance; start with a 4-tap tent), re-encode to sRGB, then compress each level; compress each mip separately (the 4x4 blocks of small mips cover big image areas).
2. Normals: filter the decoded vector (x, y, z) by averaging, keep the average length `|Na|` for the roughness step, then renormalise before storing the unit vector's XY in BC5 [S35: averaging unit normals gives vectors shorter than 1; shortening measures variation].
3. Roughness from normal variance (Toksvig) [S35]: for Blinn-Phong exponent `s` the widened exponent is `s' = s * ft`, with `ft = |Na| / (|Na| + s*(1 - |Na|))` with the energy-preserving intensity factor `(1 + ft*s)/(1 + s)` (eq. 8); a short averaged normal means a wider fainter highlight. For GGX roughness use `s = 2/alpha^2 - 2` and `alpha' = sqrt(2/(s' + 2))` (standard Blinn-GGX conversion, our judgement), `alpha = roughness^2`. Bake into the roughness channel of each ORM mip (so the shader needs nothing extra). Caveats [S36]: Toksvig and Hill-style filtering reduce sparkle but change appearance on constant-curvature objects and can add temporal instability; a blog summary seen in a search result (not a source we read) says Toksvig misbehaves on maps mixing bumpy and flat areas. Add a roughness floor (e.g. 0.045) and a screen-space derivative term in the shader later.
4. Height: filter by min or by mean? For POM, mean preserves the average depth plane; keep mean and fade POM with LOD (our judgement). Metallic: filter by mean in linear.
5. Mip chains for texture arrays: all layers same size; mips down to 4x4 then 2x2 and 1x1 stored in one block (compression of the last 2 levels is padded).
6. Validate: [ ] distant grazing view of a brick wall: no sparkle swimming; [ ] no seams between mips; [ ] sRGB albedo mean colour constant across mips within 1 %; [ ] BC5 Z reconstruction non-NaN (clamp `1 - x^2 - y^2` at 0).

### 3.9 Geometry-side scaling

Mesh pipeline (offline or at load) in meshoptimizer's recommended order [S28]: (1) index and weld duplicates (`generateVertexRemap`, binary-equal vertices, zero padding); (2) vertex cache optimisation (`optimizeVertexCache`; the FIFO variant, cache size 16, is about 2x faster but worse); metrics: ACMR worst 3, grids approach 0.5, real meshes 0.5 to 1.5; ATVR best 1.0; (3) overdraw optimisation (`optimizeOverdraw`, threshold 1.05 = allow 5 % worse cache hit ratio; benefit depends on hardware: "tiled deferred GPUs gain little", so measure; needs float3 positions first in the vertex) (we have a prepass, so overdraw reordering mostly benefits the prepass and shadows); (4) vertex fetch optimisation (`optimizeVertexFetch`, reorders vertices in order of use, overfetch metric best 1.0); (5) quantisation: positions as 16-bit normalised relative to the mesh AABB or half floats, normals/tangents 10-bit snorm each packed in 32 bits (octahedral 2x8 or 2x16 also supported by the filters), UVs 16-bit normalised or half; dequantise as unorm `v/(2^N - 1)` and snorm `v/(2^(N-1) - 1)`; 10 to 12 bits per component for normals and tangents is enough [S28]; (6) filter degenerate/duplicate triangles after quantisation (`filterIndexBuffer`); (7) shadow index buffer: `generateShadowIndexBuffer` keyed on position only, run the cache optimiser on it too; most useful with many attribute seams [S28]. Intel: SoA vertex streams with position in its own stream; output only attributes the next stage reads; instanced attributes are not cached by the vertex cache so load them explicitly in the vertex shader [S23, S24]. For the prepass and shadow passes use the position-only stream and the shadow index buffer (the prepass also needs normals/velocity: use a second stream, our judgement).

Vertex encode formats on wgpu (our judgement): `Unorm16x4` positions (relative to per-mesh bounds in the instance data), `Snorm16x2` or `Unorm10-10-10-2`-like via `Unorm10_10_10_2` vertex format (exists in wgpu 25+? unverified), `Float16x2` or `Unorm16x2` UVs.

LOD selection and hysteresis (our judgement built on [S28]):
- Error metric: per-LOD object-space error `lod_error` from `meshopt_simplify` (accumulate errors down the chain); screen-space pixel error `err_px = lod_error / (d * 2 * tan(fovy/2) / screen_h)` [S28 gives `e = d * (tan(fovy/2)*2/screen_h)` as the pixel-size conversion and compares `e * lod_factor >= lod_error`]; pick the coarsest LOD with `err_px <= tau_px`, `tau_px = 1.0` High, 1.5 Medium, 2.0 Low (distance scale `lod_bias` already exists in settings [README]).
- Hysteresis: switch to a coarser LOD when `err_px < 0.8 * tau_px`, back to finer when `err_px > 1.1 * tau_px`; equivalent 10 to 20 % distance band; LOD should depend on render-scale-independent pixel size (use OUTPUT height) so DRS does not cause LOD popping (our judgement).
- Dithered cross-fade: during a transition (0.25 to 0.4 s) draw both LODs with complementary stochastic masks; mask = `step(ign(pixel), fade)`; with TAA (S1 notes noise is filtered by TAA) this blends well. Because the forward pass is `depth == equal` against the prepass, only the PREPASS needs the dithered discard: fragments discarded there never write depth, so the forward pass shades only the survivors and needs no discard. Keep cross-fading objects in a separate prepass pipeline with alpha-test to preserve early-Z for the rest (alpha-test/discard disable early depth-write optimisations in general; Intel only says use `discard` for pixels that do not contribute when depth testing is disabled [S24]).
- Simplification options for LOD chains [S28]: `target_error` relative to extents (1e-2 = under about 1 % of extents); weld first or seams stall the simplifier; `LockBorder` for independently simplified pieces; attribute weights: normals/colours about 1.0, UVs about 10 to 100 (or 1/sqrt(average UV area)) with `simplifyWithAttributes`; `ErrorClamped` when error drives LOD selection; generate LODs by simplifying the previous LOD; vertex fetch order coarsest first in one index buffer. Targets (our judgement): LOD0 for the first 8 m, then halve the triangle count each doubling of distance; aim for a visible-triangle budget of 0.6 to 1.0 M main view plus 0.3 M per cascade.
- Shadow pass triangle reduction: cascades 1 to 3 render LOD+1 or +2 coarser; use the shadow index buffer; cull per cascade by the cascade frustum AND by caster bounding volume (a caster outside the main frustum but inside the light-space frustum must remain); skip small casters whose projected size is under 2 shadow texels; static-cascade caching for the farthest cascade (update every 4th frame) (our judgement). Alpha-tested casters are the expensive ones.
- Occlusion culling cheap on the CPU: (a) Intel masked software occlusion culling [S27]: SIMD depth-mask rasteriser, about 3x faster than prior CPU work, culls about 98 % of what a full-res depth buffer culls, interleaves occluder rasterisation and box queries; used with a few large occluders (walls, floors, big props); library is on GitHub (not read; no Rust port verified); Intel's own guide recommends it [S24]. Budget 0.2 to 0.5 ms CPU at 256x128-ish tile resolution (our judgement). (b) Hi-Z from the previous frame needs a GPU downsample and a readback (1 to 2 frames late, wrong under fast rotation) or a GPU-driven path; skip unless draw calls explode. (c) Portal/cell visibility baked from the blueprint level is likely the cheapest if the level is room-based (our judgement, requires level-data knowledge).
- Decision rule: first measure whether the prepass is vertex-bound (section 4 item 5); if render at 0.5x scale does not cut the prepass time by about 3x, reduce triangles (LOD) before building occlusion culling.

## 4. Performance plan (ranked for OUR measured frame)

Baseline (measured by the project, High, 1920x1200): GPU 13.0 ms = forward 10.0 + prepass 1.8 + about 1.2 other; 1.9 M triangles, 290 draws; CPU cull+sort+upload 0.35 ms; Low preset 7.7 ms. Not yet present: shadows, AO, sky/clouds, TAA, bloom (ARCHITECTURE.md budgets 2.0 + 1.5 + 2.0 + 1.0 + 1.6 = 8.1 ms for them). Target 14.6 ms on 60 Hz, so the existing 13.0 ms leaves 1.6 ms for 8.1 ms of planned work: we need to recover about 6 to 7 ms before DRS. All gains are estimates (our judgement) to be replaced by measurement.

Step zero (30 minutes, no code beyond existing toggles): attribute the forward cost by ablation, each run with `--bench --preset High`:
1. `render_scale` 1.0 vs 0.7 vs 0.5: pixel-bound passes drop by about `s^2`; passes that do not are geometry/CPU/fixed.
2. max_lights 56 vs 8 vs 0 (flat ambient).
3. parallax_quality 16 vs 4 vs 0; anisotropy 16 vs 4 vs 1; detail layer on/off; texture_detail down one mip (bandwidth probe: if time drops noticeably with half-size textures, the pass is memory-bound on texture reads).
4. prepass at `s = 0.5`: if time falls by less than 2x it is vertex/triangle-bound (supports items 5, 6).
Each ablation isolates one resource: ALU (lights), sampler dependency (POM), bandwidth (texture size, aniso), geometry (triangles).

| rank | optimisation | expected gain (our judgement) | effort | risk | how to measure |
|---|---|---|---|---|---|
| 1 | Light culling: bin the 56 lights into the existing CPU froxel clusters and loop only the cluster's list (clusters.prepare exists per ARCHITECTURE); cap to 8 to 12 lights per cluster; sun separately | 2 to 4 ms of forward (a loop of 56 PBR evaluations is likely 30 to 40 % of 10 ms; spills at 16-temporary guidance [S22-S24]) | M | low | ablation 2 vs result; per-pass timer `forward`; check register spills if tooling available |
| 2 | Compress all material arrays (BC7/BC1 albedo, BC5 normal, BC7 ORM, BC4 height); drop anisotropy on sRGB albedo or move to trilinear + BC [S22-S24] | 1 to 2.5 ms and 4 to 8x less VRAM traffic and footprint (0.8 GB to about 0.15 GB) | M (offline encoder) | low-medium (artifacts, build time) | ablation 3 (texture_detail probe predicts the win); A/B: compress albedo only, then all |
| 3 | POM diet: LOD'd `textureSampleLevel` inside the loop with one LOD computed up front [S22-S24: sample_d is 1/4 rate], BC4 height, steps by angle and distance (4 to 16), fade out beyond 8 to 12 m, secant refinement instead of more steps | 1 to 3 ms | S | low (visual: parallax swimming at grazing angles) | ablation 3; screenshot A/B at 4 view angles |
| 4 | Resolution scaling as a first-class feature: stage-1 TAA + render_scale 0.8 default on High, 0.7 on Low (and the DRS controller, 3.3) | at s = 0.8: (1 - 0.64) x 11.8 = 4.2 ms minus about 2 ms upscaling and TAA cost: net 2 ms; at 0.7: net 3.5 to 4 ms | M | medium (quality) | `--bench` per scale; compare detail with the capture tool at 1920x1200 |
| 5 | Triangle budget and mesh optimisation: meshoptimizer vertex cache + fetch + overdraw order, 16-bit quantised vertices, position-only prepass/shadow stream; LOD chain with `tau_px` 1.0 to 2.0; bring 1.9 M tris toward 0.6 to 1.0 M [S23: primitive:pixel under 1:4] | prepass 1.8 to about 1.0 ms; forward vertex portion 0.3 to 1 ms; protects the shadow budget (4 cascades otherwise re-draw the same geometry 4 more times) | M-L | medium (LOD popping, content) | test: prepass at s = 0.5; meshopt analyzers for ACMR/ATVR/overfetch before and after; triangle count in `FrameStats` |
| 6 | Prepass slimming: velocity written only for dynamic objects and the camera term reconstructed in the TAA resolve from depth [S3 eq. 1]; pack normal+roughness into one `Rgb10a2Unorm` or `Rgba8Unorm`; avoid extra MRT where AO can reconstruct normals from depth | 0.3 to 0.6 ms (bandwidth: 12 B/px written at 2.3 Mpx is about 28 MB per frame, derived) | M | medium (static velocity from depth is wrong for the viewmodel and animated vertex sway) | per-pass timer prepass |
| 7 | Half/quarter-resolution effects with bilateral upsampling: GTAO (half res), clouds (quarter res + temporal), volumetric fog, particles | saves 3 to 4x on those planned passes: for the 8.1 ms plan, 2 to 3 ms off the AO + clouds + fog entries | M each | low-medium (edge halos) | per-pass timers |
| 8 | Fuse post passes: one final pass for sharpen/CA/vignette/bloom-add/exposure/tonemap/grade/dither; bloom last 3 mips in one pass; at most about 25 passes in the frame [S24: barriers cost flushes] | 0.2 to 0.5 ms | S | low | count passes in `timing::pass_names`; timer |
| 9 | FP16 arithmetic in lighting and post (`enable f16;`, Xe double-rate FP16 [S23, S24]) | 0 to 1.5 ms if ALU-bound after item 1 | M | medium (precision in reverse-Z/PBR; feature availability on ANV unverified) | A/B forward timer |
| 10 | CPU occlusion culling (masked software [S27]) or baked cell visibility | prepass/forward triangle and overdraw reduction in occluded rooms: 0.3 to 1.5 ms depending on level, 0.2 to 0.5 ms CPU cost | M-L | medium | count of instances drawn/culled; triangles; only after item 5 measurement says vertex-bound |
| 11 | Static shadow caching and cascade update staggering (far cascades every 2nd to 4th frame), coarser LOD in shadow passes, shadow index buffers | 0.5 to 1.2 ms from the 2.0 ms shadow budget | M | low | per-cascade timer |
| 12 | Present/pacing: Fifo with latency 1 to 2, DRS to hold the period | removes judder, not ms | S | low | frame-time histogram p99/p50 in `--bench --windowed` |

Recommended order of work: step zero, then 1, 3, 2 in parallel (different owners), then 4 (stage-1 TAA already in the plan), 5 starting with measurement, 8, 7 as the effects arrive, 6/9/10/11 only if measurements demand.

Projected frame at High after items 1 to 5 (our judgement): forward 10.0 to about 5.5 (clustering -2.5, POM -1.2, textures -1.0, geometry -0.3), prepass 1.8 to 1.2, then +2.0 shadows +1.0 AO (half-res) +1.5 sky/clouds (quarter-res) +0.7 transparents +2.0 post/TAA gives about 15 ms at s = 1.0 (arithmetic: 5.5 + 1.2 + 1.2 other + 7.2 new work); at s = 0.8 TAAU-lite about 12 to 12.5 ms, leaving 2 ms of headroom, and s = 0.7 about 11 ms. This matches the ARCHITECTURE.md budget table only if items 1 to 3 land.

Measurement rules: always use the per-pass GPU timers; report p50 and p95 over a 20 s scripted route; discard the first 120 frames; fix the CPU governor/balanced profile and record battery vs AC state (the machine is often on battery in balanced mode; GPU clocks may be lower there, so keep both measurements); never optimise on a single capture view.

## 5. Gaps (what we could not find or verify)

- INSIDE slides and shader (Pedersen/Playdead): the primary source for 3x3 closest-depth dilation, feedback min/max by luma, and the motion-blur-in-TAA transition was not obtained; those details come from [S1, S3] and our judgement. Recommend fetching the GDC Vault slides or the Playdead repository manually.
- FSR2 pass internals with constants (depth clip `Ksep`, lock thresholds, luma-instability formula, accumulation `tau` update, Lanczos approximation, RCAS sharpness parameter): the documentation pages did not contain them and the source code was not read. Our TAAU-lite uses our own constants (marked).
- XeSS internals are neural-network based and only conceptually documented (jitter, mip bias, motion vector conventions) [S10]; no XeSS implementation guidance beyond that.
- Intel Xe2-specific guidance: none found. Xe-LP/Xe-HPG guides are the proxy [S23, S24]; whether Xe2 uses tile-based rendering or what its render-target compression rules are is unknown. No ANV/Mesa driver notes were read (CCS compression, Vulkan extension behaviour, `VK_EXT_present_timing`).
- wgpu 31 specifics not verified against docs: `PipelineCache` availability on Vulkan, `SHADER_F16`, `Rg11b10Ufloat` renderability, `Unorm10_10_10_2` vertex format, `desired_maximum_frame_latency`, exact timestamp feature names, max bindings per stage. Check each on the target machine with an adapter-capabilities dump (`--list-views`-style tool) before relying on it.
- BC7: per-mode bit layouts and partition tables (MS/Khronos spec) not read; bc7enc16 README only. BC1 cluster-fit details from general knowledge. No Rust encoder crate was evaluated.
- AgX: the original Sobotka repository and its "looks" (punchy, golden) not read; the sRGB<->Rec.2020 matrices were not in the excerpt (derive and assert). Tony McMapface LUT dimensions and sampling code not read. Uchimura not read.
- Histogram metering: no source gives metering weights, percentiles, adaptation constants, or per-level EV clamps; our values are judgement. S20 left `minLogLum` and range unspecified.
- Motion blur: McGuire 2012 original and its constants (tile size, sample count, jitter) not obtained; appendix pseudocode of [S34] not extracted. DOF details only from the CoD:AW page summary [S11].
- Dynamic resolution: no source gives a control law with constants (Binks' formula is an image; the Intel CBR sample parameters were only seen in a search snippet). The controller in 3.3 is our design.
- Hi-Z/GPU-driven occlusion (Aaltonen/Haar 2015) not read; masked occlusion paper not read beyond the abstract [S27]; no Rust implementation verified.
- Cost numbers: all millisecond estimates for TAA, TAAU-lite, bloom, final pass and DRS overhead are extrapolations (from [S4] PS4 numbers and bandwidth arithmetic), not measurements on an Arc 140V. The first implementation task for each pass must produce the real number.
- Golden-hour look: no source quantifies exposure compensation or grade for golden hour; EC offsets are starting points for art direction.
- Lunar Lake memory bandwidth: measured numbers come from charts summarised by a fetch tool and are approximate; theoretical 136.5 GB/s assumes a 128-bit LPDDR5X-8533 interface (unverified).
