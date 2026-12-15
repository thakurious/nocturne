# GI, AO and reflections: external references

Scope: indirect lighting on a budget for Kestrel Range (ambient occlusion, cheap GI, sky visibility, screen-space reflections, specular occlusion) on wgpu 31 / Vulkan, Arc 140V (Xe2 iGPU), 1920x1200, 45 to 60 FPS.
Written by the GI/AO/reflections research pass. Nothing here is engine code; every brief is meant to be implementable without opening the sources.

Conventions used in this file:
- `[Sn]` = source id from section 1 (with section/figure where useful). `[L]` = verified on this machine (vulkaninfo, wgpu source in the cargo registry).
- "(our judgement)" = our own design decision, derivation or estimate, not stated by a source.
- "(est.)" = a cost estimate scaled from a published number on other hardware. NONE of the ms figures for Arc 140V were measured; the engine's own pass timers must confirm them.
- Render-target facts come from `crates/kiln_render/README.md` (reverse-Z infinite projection, depth 1 = near; `normal_rough` = world GEOMETRIC normal + roughness FACTOR; HDR Rgba16Float; stub `gtao.rs`; hook `ambient_light`; settings `gtao_quality`, `gi_quality`, `ssr_quality`; default wgpu limits).

## 1. Source index

Depth: 1 = passing mention, 5 = the reference to build from. Status: "READ fully" = the whole text was fetched and read; "READ partly" = relevant sections read.

| id | title | author / org | year | URL | type | depth | status | what it gives us |
|---|---|---|---|---|---|---|---|---|
| S1 | XeGTAO README | Strugar, Mccalla / Intel GameTechDev | 2021 | https://github.com/GameTechDev/XeGTAO | repo doc | 5 | READ fully | presets, noise (Hilbert+R2), denoise, bent normals, bandwidth tricks, perf on i7-1195G7 iGPU |
| S2 | XeGTAO.hlsli (shader core) | Intel | 2021 | https://github.com/GameTechDev/XeGTAO (Source/Rendering/Shaders/XeGTAO.hlsli) | source (read via extraction; described here in our words) | 5 | READ partly (algorithm, constants, denoiser) | exact horizon loop, falloff, arc integral, bent normal formulas, edge detect, denoise weights, depth prefilter |
| S3 | XeGTAO.h (settings/constants) | Intel | 2021 | same repo | source | 4 | READ partly | default settings (radius 0.5, multiplier 1.457, falloff 0.615, power 2.2, mip offset 3.30), mip count 5, Hilbert level 6 |
| S4 | vaGTAO.hlsl (kernels) | Intel | 2021 | same repo | source | 3 | READ partly | quality level -> (slices, steps/side) mapping, kernel sizes, formats |
| S5 | Practical Real-Time Strategies for Accurate Indirect Occlusion (memo ATVI-TR-19-01, the SIGGRAPH 2016 course material) | Jimenez, Wu, Pesce, Jarabo / Activision | 2016/2019 | https://www.activision.com/cdn/research/Practical_Real_Time_Strategies_for_Accurate_Indirect_Occlusion_NEW%20VERSION_COLOR.pdf | paper | 5 | READ fully (appendix C only skimmed) | GTAO integral, multi-bounce polynomial, bent normal, visibility cone, GTSO specular occlusion, half-res + spatio-temporal scheme |
| S6 | Screen Space Indirect Lighting with Visibility Bitmask (Visual Computer) | Therrien, Levesque, Gilet | 2023 | https://arxiv.org/abs/2301.11376 | paper | 5 | READ (sections 1 to 4.1 closely, rest skimmed) | bitmask horizon search, AO/ambient/indirect-diffuse use, thickness, cost vs GTAO |
| S7 | Scaling Probe-Based Real-Time Dynamic GI for Production (JCGT 10(2)) | Majercik, Guertin, Nowrouzezahrai, McGuire / NVIDIA | 2021 | https://jcgt.org/published/0010/02/01/ (arXiv 2009.10796) | paper | 4 | READ partly (sections 3, 4, 5.x, 7) | DDGI production constants: 8x8 irradiance / 16x16 distance octahedral, self-shadow bias, backface rule, hysteresis, probe sleeping |
| S8 | Dynamic Diffuse GI with Ray-Traced Irradiance Fields (JCGT 8(2)) | Majercik, Guertin, Nowrouzezahrai, McGuire | 2019 | https://jcgt.org/published/0008/02/01/ | paper | 3 | NOT READ (the PDF is 137 MB, skipped on bandwidth grounds); [S7] restates it | - |
| S9 | Radiance Cascades paper | Sannikov | 2023 | https://github.com/Raikiri/RadianceCascadesPaper | paper | 3 | NOT READ (raw PDF URL returned 404); covered through [S10], [S11] | - |
| S10 | Split Radiance Cascades: Real-Time GI via Sparse Radiance Probes | Freeman, Sannikov, Pitt-Francis | 2026 | https://arxiv.org/pdf/2607.20384 | paper | 4 | READ partly (intro, method summary, perf table) | RC definition (K, l, spacing/ray-length scaling), real cost: 13.2 ms single frame on an RTX 3080 Laptop |
| S11 | Exploration and Optimization of Radiance Cascades for Real-Time Applications (Chalmers MSc) | Gavras | 2025 | https://odr.chalmers.se/bitstreams/256da4eb-990c-4e51-aae1-c7878609e314/download | thesis | 3 | READ partly (results) | 3D screen-space RC: 32 to 156 ms at 1080p on an M1; quotes 30 to 50 ms on RTX 3060 from the original author |
| S12 | Volumetric Global Illumination at Treyarch (SIGGRAPH 2016 Advances) | Hooker / Activision | 2016 | https://www.activision.com/cdn/research/Volumetric_Global_Illumination_at_Treyarch.pdf | slides | 4 | READ fully (slide text; images not seen) | ambient-cube volume with 3 fetches, convex room volumes with feathered planes for leak control, probe validity near geometry |
| S13 | The design and evolution of the UberBake light baking system (SIGGRAPH 2020) | Seyb, Sloan, Silvennoinen, Iwanicki, Jarosz | 2020 | https://www.activision.com/cdn/research/The_design_and_evolution_of_the_UberBake_light_baking_system_FINAL.pdf | paper | 4 | READ partly (sections 1, 2) | precomputed light transport, linear blending of precomputed scenarios, local light grids + self-visibility, what ships in AAA |
| S14 | Multi-Scale Global Illumination in Quantum Break (SIGGRAPH 2015 Advances, speaker notes) | Silvennoinen, Timonen / Remedy | 2015 | https://www.advances.realtimerendering.com/s2015/SIGGRAPH_2015_Remedy_Notes.pdf | slides+notes | 5 | READ (notes, GI volume parts and the screen-space half) | GI volumes with precomputed sun/sky transport, LSAO + SSR costs on Xbox One, reprojected-colour trick, 4 frames |
| S15 | Radiosity Architecture / Enlighten in Frostbite (SIGGRAPH 2010 Advances) | Einarsson (Geomerics), Nilsson (DICE) | 2010 | https://www.advances.realtimerendering.com/s2010/Martin-Einarsson-RadiosityArchitecture(SIGGRAPH%202010%20Advanced%20RealTime%20Rendering%20Course).pdf | slides+notes | 4 | READ partly (architecture half) | single-bounce feedback loop, cacheable output, staggered sun updates, convergence in about 4 frames, precomputed form factors |
| S16 | Stupid Spherical Harmonics (SH) Tricks | Sloan | 2008 | https://www.ppsloan.org/publications/StupidSH36.pdf | paper | 4 | READ partly (irradiance, ringing/windowing, ambient cube appendix) | SH L2 for irradiance, Hanning/Lanczos windowing, zonal harmonics, ambient-cube <-> SH |
| S17 | An Efficient Representation for Irradiance Environment Maps | Ramamoorthi, Hanrahan | 2001 | https://cseweb.ucsd.edu/~ravir/papers/envmap/envmap.pdf | paper | 4 | READ partly | 9-coefficient irradiance constants (c1..c5), <3% worst-case, ~1% average error |
| S18 | Shading in Valve's Source Engine (SIGGRAPH 2006 course) | Mitchell, McTaggart, Green | 2006 | https://advances.realtimerendering.com/s2006/Chapter7-Shading_in_Valve's_Source_Engine.pdf | course notes | 3 | READ partly (7.4) | ambient cube definition and evaluation, irradiance volume granularity |
| S19 | Dynamic Occlusion with Signed Distance Fields (SIGGRAPH 2015 Advances) | Wright / Epic | 2015 | https://advances.realtimerendering.com/s2015/DynamicOcclusionWithSignedDistanceFields.pdf | slides+notes | 4 | READ fully | SDF sky occlusion: 9 cones, 10 m max distance, 1/8-res trace + bilateral up, 4x temporal; PS4 3.7 ms at 1080p |
| S20 | Lumen: Real-time GI in Unreal Engine 5 (SIGGRAPH 2022 Advances) | Wright, Narkowicz, Kelly / Epic | 2022 | https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-Lumen-Wright%20et%20al.pdf | slides+notes | 3 | READ partly (perf tables) | honest cost of a production dynamic GI: 2.8 to 4.3 ms High (1/16 rpp) on PS5 at 1080p, 6.4 ms with HWRT |
| S21 | Signed Distance Fields Dynamic Diffuse Global Illumination | Hu, Yip, Alonso, Gu, Tang, Jin | 2020 | https://arxiv.org/abs/2007.14394 | paper | 4 | READ partly | DDGI with software SDF tracing instead of RT hardware: 22x14x32 probes, 1.67 ms total at 1080p on RTX 2080 Ti, <5 ms on GTX 970M lowest |
| S22 | Stochastic Screen-Space Reflections (SIGGRAPH 2015 Advances) | Stachowiak, Uludag / EA | 2015 | https://www.slideshare.net/slideshow/stochastic-screenspace-reflections/51840375 (official page: https://www.ea.com/frostbite/news/stochastic-screen-space-reflections) | slides | 5 | READ partly (via a fetch-tool extraction of the slide text; original PDF not obtained) | half-res 1 ray + 4 resolve, BRDF/pdf weighted neighbour reuse, temporal with reflection depth, cone-footprint prefilter bias 0.7, PS4 2.19 ms at 1600x900 |
| S23 | Efficient GPU Screen-Space Ray Tracing (JCGT 3(4)) | McGuire, Mara | 2014 | https://jcgt.org/published/0003/04/04/ | paper | 4 | READ (algorithm text, parameters, perf) | perspective-correct DDA march, stride/jitter/thickness, 1.2 ms (Titan) / 6.4 ms (GT 650M) for 25 iterations at 1080p |
| S24 | FidelityFX Stochastic Screen-Space Reflections 1.5 | AMD GPUOpen | 2024 | https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/ | docs | 3 | READ partly (first 100k of 110k chars; perf table was in the unread tail) | pass structure: 7-mip R32F Hi-Z, tile classification, ray list, blue-noise, roughness threshold fallback to cube map, variance-guided ray count |
| S25 | Sampling the GGX Distribution of Visible Normals (JCGT 7(4)) | Heitz | 2018 | https://jcgt.org/published/0007/04/01/paper.pdf | paper | 4 | READ (listing + estimator) | exact VNDF sampling routine and the low-variance weight F*G2/G1 |
| S26 | Moving Frostbite to Physically Based Rendering (course notes v3.2), 4.10 | Lagarde, de Rousiers | 2014 | https://seblagarde.wordpress.com/wp-content/uploads/2015/07/course_notes_moving_frostbite_to_pbr_v32.pdf | course notes | 3 | READ partly (4.10.2) | specular occlusion function, why AO is the wrong scale for glossy |
| S27 | Adaptive Probe Volumes: sky occlusion | Unity docs | 2025 | https://docs.unity.com/en-us/engine/current/manual/lighting-overview/lighting/probevolumes/probe-volumes-change-lighting-at-runtime/skyocclusion | docs | 3 | READ | shipping precedent: baked per-probe sky occlusion (+ optional direction) times a runtime sky colour; gray albedo override for bounces |
| S28 | wgpu docs: ray tracing extension | wgpu project | 2026 | https://wgpu.rs/doc/wgpu/documentation/extensions/ray_tracing/index.html | docs | 4 | READ | ray queries only, experimental, no refit, `enable wgpu_ray_query;` |
| S29 | wgpu-types 31.0.1 / naga 31.0.1 source (local cargo registry) | wgpu project | 2026 | `~/.cargo/registry/src/*/wgpu-types-31.0.1/src/{features,limits,tokens}.rs, texture/format.rs` | source (a dependency, not another project) | 5 | READ partly | exact storage-format and limit facts for compute passes, ExperimentalFeatures token |
| S30 | Intel Arc Graphics Developer Guide for Real-Time Ray Tracing in Games | Intel | 2023 | https://www.intel.com/content/www/us/en/developer/articles/guide/real-time-ray-tracing-in-games.html | docs | 3 | READ | ray queries run synchronously (no thread sorting), avoid groupshared with ray queries, rebuild TLAS every frame, Xe-HPG only (Xe2 not covered) |
| S31 | Intel Arc A-series Graphics Gaming API Developer and Optimization Guide | Intel | 2023 | https://www.intel.com/content/www/us/en/developer/articles/guide/arc-a-series-gaming-api-developer-optimization.html | docs | 4 | READ | compute-shader guidance for Xe-HPG (8x8 groups, <=16 temporaries, FP16 double rate, read-only vs read/write cost); discrete GPUs only |
| S32 | Precomputed Lighting in Call of Duty: Infinite Warfare (SIGGRAPH 2017 Advances) | Iwanicki, Sloan | 2017 | https://advances.realtimerendering.com/s2017/Precomputed%20Lighting%20in%20CoD%20IW_20_PPS.pdf | slides+notes | 3 | READ partly (probe/light grid part) | automatic probe placement, per-probe leak-limiting visibility (15 values x 8 bit), about 100k probes = 60 MB, lookup 0.2 to 0.4 ms on console |
| L1 | vulkaninfo on the target laptop | - | 2026-12 | local | measurement | 4 | run locally | Mesa 26.3.1 (ANV) on "Intel(R) Graphics (LNL)" exposes VK_KHR_ray_query, VK_KHR_acceleration_structure, VK_KHR_ray_tracing_pipeline, VK_KHR_cooperative_matrix; subgroup size 32; 48 KiB max compute shared memory; shaderFloat16 true |

NOT READ (could not be fetched or read; no brief depends on them):
- Uludag, "Hi-Z Screen-Space Cone-Traced Reflections", GPU Pro 5 (2014): paywalled (O'Reilly preview only); the code was never released. Hi-Z traversal in brief 3.5 is reconstructed from [S22], [S24], [S5]'s description and our own derivation.
- Dachsbacher and Stamminger, "Reflective Shadow Maps" (I3D 2005): no fetchable copy found (the author URL gave 404; the Intel "Layered RSM" PDF returned HTML). RSM is assessed only through descriptions in [S6], [S21].
- Aaltonen, Claybook GDC 2018 SDF ray tracing: GDC Vault page only (video, account wall). No slides found.
- Mayaux, "Horizon-Based Indirect Lighting" (HBIL, 2018): the PDF was referenced from an 80.lv article but not located; HBIL is described through [S6].
- Majercik 2019 DDGI ([S8]) and Sannikov's Radiance Cascades paper ([S9]): see table.
- Silvennoinen et al., "Large-Scale GI in Call of Duty" and the Modern Warfare precomputed-lighting extensions: found as listings only.
- Intel documentation of Xe2 ray-tracing throughput: none found. Ray-query cost on Arc 140V is UNKNOWN.
- GPUOpen SSSR performance table: in the unread tail of [S24].

## 2. Recommended design for Kestrel Range

### 2.1 One-page summary

The look we are missing (warm sand bounce into shaded walls, dark interiors, grounded props) needs three separable things. Each is solved at the scale where it is cheap:
1. Near-field occlusion (cm to 2 m): GTAO / XeGTAO with bent normals and the Jimenez multi-bounce correction, running in the existing `gtao.rs` slot. [S1][S2][S5]
2. Mid/large-field indirect light and sky visibility (2 m to the whole level): a probe volume of ambient cubes whose entries are driven by PRECOMPUTED transport baked at load, because the level is static and known and only the sun and sky vary. Called here KPB (Kestrel Probe Bounce, our design built from [S12][S13][S14][S15][S32]). No per-pixel tracing, no hardware RT needed, no noise, no temporal lag beyond a 4-frame bounce feedback.
3. Specular: stochastic Hi-Z SSR on a roughness-gated subset of pixels, fallback to dynamic sky radiance times baked directional sky visibility times specular occlusion. [S22][S23][S25][S26]

| tier (`QualityPreset`) | AO (`gtao_quality`) | indirect diffuse (`gi_quality`) | sky visibility | SSR (`ssr_quality`) | spec occlusion | est. GPU ms (AO / GI / SSR) |
|---|---|---|---|---|---|---|
| Low | optional: XeGTAO "Low" (1 slice x 2 steps/side) at HALF res + bilateral upsample; README says off, but it is the biggest grounding win per ms, so we recommend keeping it if the budget allows | gi 0: analytic ground bounce (e) with sun-driven ground colour + hemisphere | baked probe sky-visibility only (no runtime transport) or none | off, reflection = sky radiance x specular occlusion | Lagarde formula | 0.3 / 0.05 / 0 (est.) |
| Medium | XeGTAO "Low" (1,2) full res, bent normals off, 1 denoise pass | gi 0 + baked sky visibility volume | probe volume sky term (static data, sky colour dynamic) | off | Lagarde | 0.5 to 0.8 / 0.1 / 0 |
| High | XeGTAO "Medium" (2 slices x 2 steps/side) + bent normals, multi-bounce on | gi 1: KPB (surfel lighting + probe gather + 3-fetch ambient cube shading) | KPB L2 sky visibility + GTAO bent normal | half-res Hi-Z stochastic, roughness <= 0.35, 4-sample resolve, TAA does the temporal part | Lagarde x cone overlap with probe directional visibility | 0.9 to 1.5 / 0.5 to 0.7 / 0.6 to 1.0 (est.) |
| Ultra | XeGTAO "High" (3,3) + bent normals, 2 denoise passes if TAA is off | gi 2: KPB + SSILVB screen-space indirect (half res, radius 2 to 3 m, previous-frame colour) with plain AO instead of the multi-bounce polynomial | same | roughness <= 0.6, own temporal accumulation with reflection-depth reprojection | GTSO-style (cone intersection or 4D LUT computed at load) | 1.3 to 2.2 / 1.3 to 1.9 / 1.5 to 2.2 (est.) |

Estimates were derived like this (our judgement): XeGTAO High is 2.39 ms at 1920x1080 on an i7-1195G7 iGPU [S1]; Medium is about 2/3 of High and Low about 2/3 of Medium [S1]; bent normals add about 25% [S1]; we assume Arc 140V is 1.5x to 2.5x the Xe-LP iGPU and scale by 1920x1200 / 1920x1080 = 1.11. The High tier therefore lands near the README budget (AO 1.5 ms + 1.5 to 2 ms for GI plus reflections); Ultra deliberately exceeds it.

### 2.2 Why this and not something else (short; full comparison in section 4)

- Fully dynamic GI is too expensive here. Lumen software tracing costs 2.8 to 4.3 ms on PS5 at 1080p High settings [S20]; Split Radiance Cascades 13.2 ms on an RTX 3080 Laptop [S10]; screen-space 3D radiance cascades 30 to 150 ms class [S11]; even the cheap software-SDF DDGI of [S21] is 1.67 ms on an RTX 2080 Ti at 1080p. Arc 140V is a fraction of those GPUs.
- The level is static and known at load, so the expensive part of probe GI (visibility, i.e. "which surface does this probe see") can be traced ONCE on the CPU and turned into a tiny sparse matrix per probe. Runtime only multiplies that matrix by per-surface radiance. This is the Enlighten-style architecture: precomputed form factors, single-bounce feedback loop, cacheable output, staggered updates for a slowly moving sun [S15]; Quantum Break shipped the same idea with sun/sky transport stored in a GI volume and dynamic time of day [S14]; UberBake shows that linear transport precomputation is what AAA ships [S13].
- Sun and sky are the only dynamic lighting that matters for bounce, and both are LINEAR inputs to the transport (light transport is linear in the light). That is why precomputed transport can follow a scrubbed time of day with no re-bake.
- Hardware ray queries exist on this exact GPU and wgpu 31 exposes them (experimental), but their cost on Xe2 is unknown and wgpu has no BVH refit. We keep them for an Ultra-only experiment (brief 3.7), not the baseline. [S28][S29][S30][L1]

### 2.3 Concrete changes this needs from the render foundation (owners must agree)

1. `ao_tex` (group 1, binding 5): change format R8Unorm -> Rgba8Unorm, rgb = bent normal (view space, *0.5+0.5), a = visibility. Reason: wgpu 31 does NOT allow R8Unorm, R16Float or Rg16Float as write-only storage textures by default (only Rgba8Unorm, Rgba16Float, R32Float, Rgba32Float, R32Uint and a few others) [S29 texture/format.rs `guaranteed_format_features`], so a compute GTAO cannot write R8Unorm. Existing shader code reads `.r`; switch to `.a`.
2. Default limits are binding for compute: `max_storage_textures_per_shader_stage = 4`, `max_compute_workgroup_storage_size = 16384`, `max_compute_invocations_per_workgroup = 256`, `max_bind_groups = 4` [S29 limits.rs]. XeGTAO's 5-mip depth prefilter (5 storage writes) must be split into two dispatches or reduced to 4 mips (brief 3.1). The target adapter itself offers 48 KiB shared memory [L1], but README says "stay within default limits"; keep to defaults.
3. New group-1 resources (sampled textures stay <= 16 per stage; today about 5 are used in group 1 and 3 in group 2): `probe_vol_a`, `probe_vol_b` (texture_3d<f32>, Rgba16Float), `ssr_tex` (texture_2d<f32>, Rgba16Float), plus a small uniform `GiParams` (volume origins, extents, spacings, sky L2 coefficients). A 4D GTSO LUT (Ultra) would be one more.
4. Frame order: `gtao.record` stays at [4]. Add `ssr.record` after the prepass (before forward) using the PREVIOUS frame's final HDR as colour source (this is what [S14] and [S22] do: reproject the hit to the previous frame and read its colour), and `gi.update` (surfel lighting + probe gather) after `sky.update_luts` [6] (it needs `sky_radiance`). This keeps forward+ single-pass; no post-composite of reflections is needed.
5. Previous-frame HDR must be available whether or not TAA is on: README says `hdr[1]` holds the TAA result only when TAA wrote it. When TAA is off a copy (Rgba16F, about 18 MB of traffic at 1920x1200 or about 0.15 ms est.) is required.
6. Prepass `normal_rough` is the GEOMETRIC normal and the roughness FACTOR (no ORM texture, no normal map). Fine for GTAO (it wants the geometric normal). For SSR the result will look mirror-flat on normal-mapped metal and ignore the roughness texture. Recommended: for materials flagged glossy (factor roughness < 0.5), let the prepass also fetch normal map and ORM.g (cheap: one extra texture pair only for those materials) and write the SHADING normal and final roughness. Decision belongs to the foundation owner; brief 3.5 lists the cost of not doing it.
7. Viewmodel pixels use depth compressed into [0.9, 1] with a different FOV [README]; every screen-space pass must skip depth >= 0.9 (our judgement; verify against `prepass.wgsl`) or the weapon will occlude/light the world wrongly.
8. Add debug views (README lists 0 to 8): bent normal, raw vs denoised AO, GTAO edges, probe volume slice, bounce-only, SSR confidence, SSR ray-step heat map.

### 2.4 Order of work for the implementers
1. GTAO (3.1) with bent normals and multi-bounce; verify with the validation list. Biggest visual win, lowest risk.
2. Specular occlusion + analytic bounce (3.6, 3.3 option e) as the Low fallback; fixes "floating props" and flat sides even before probes.
3. KPB baking on the CPU + probe volume shading (3.3, 3.4). Gate behind `gi_quality >= 1`.
4. SSR (3.5).
5. Ultra extras: SSILVB (3.2), GTSO LUT (3.6), ray-query experiment (3.7).

## 3. Implementation briefs

### 3.0 Shared notes for all compute passes on wgpu 31 / Intel Xe (read first)

- Storage-texture formats usable with `textureStore` without extra features: Rgba8Unorm, Rgba8Snorm, Rgba8Uint/Sint, Rgba16Uint/Sint/Float, R32Uint/Sint/Float, Rg32Uint/Sint/Float, Rgba32Uint/Sint/Float. NOT usable: R8Unorm, Rg8Unorm, R16Float, Rg16Float, Rgba8UnormSrgb, Rg11b10Ufloat. Only the R32 formats support read-write storage. [S29]. Consequences: single-channel intermediate = R32Float (4 B/px) or pack into Rgba8Unorm; "edges" = R32Uint or an extra Rgba8Unorm channel.
- No sampler is needed for compute reads: use `textureLoad(tex, coord, mip)` on `texture_2d<f32>` / `texture_depth_2d`. R32Float is unfilterable anyway unless FLOAT32_FILTERABLE.
- Thread groups: 8x8 for 2D passes, 64x1 for linear passes. Intel guidance for Xe-HPG: 8x8 "performs well", keep groups a multiple of 32 threads, groups >= 256 threads risk occupancy; SIMD width varies 8/16/32 so never assume a wave size [S31]. On this machine subgroup size is 32 [L1]. Avoid `Features::SUBGROUP` unless a pass needs it (not needed by anything below).
- Registers: aim for <= 16 live temporaries; avoid non-uniform constant-buffer indexing; early-out aggressively [S31].
- Read-only data is much cheaper than read/write [S31]; do not bind an image as read_write unless necessary (only R32 formats could).
- Math: sin/cos/rsqrt/log2/exp2 are quarter-rate (2 ops/clk vs 8 for MAD), POW and divide are 1/8 [S31 table 2]. In the GTAO inner loop precompute per-slice constants, use `exp2/log2` only where unavoidable, replace `acos` by a polynomial approximation (XeGTAO uses a fast acos; [S5] notes three acos per direction can be approximated).
- f16: Xe has double-rate FP16 [S31], `adapter` reports shaderFloat16 [L1]; wgpu needs `Features::SHADER_F16` and `enable f16;`. XeGTAO reports 5 to 20% gains from half math but also some driver regressions [S1]. Treat as a later optimisation, behind a flag.
- Depth conventions: Depth32Float, reverse-Z infinite, depth = near / view_z (our judgement; follows from the stated projection: clip.z = near, clip.w = view distance; confirm in `globals.rs`). Therefore `view_z = near / depth`, `depth = 0` is sky/infinity, and larger depth = NEARER. All min/max logic in Hi-Z and horizon searches flips: the conservative "nearest surface in a cell" is the MAX depth value.
- Because depth is `near / z`, depth is AFFINE in screen space along any line (1/z is linear in screen position). Hi-Z/SSR rays can be marched as straight lines in (u, v, depth) space with no perspective division (our derivation).
- Use the JITTERED matrices (`inv_proj`, `view_proj`) for reconstructing positions from prepass depth, since the prepass was rasterised with them; use `*_nj` only for velocity/reprojection. The jitter is only an NDC xy translation, so `depth = near / z` still holds.
- Frame/blue-noise: derive per-pixel noise from pixel coordinate and `G.params.x` (frame index). No texture assets; generate any LUT in code at startup.
- Timing: every new pass gets a `pass_names` entry so `FrameStats` shows it. Estimates in this file are to be replaced by those numbers.

### 3.1 Ground-truth ambient occlusion (GTAO / XeGTAO)

Source basis: [S5] (math), [S1][S2][S3][S4] (production implementation, constants), [S31] (Intel hardware advice).

#### 3.1.1 Mechanism (what the integral is)
Per pixel, visibility (1 = open) is the cosine-weighted visible fraction of the hemisphere around the normal, computed as the average over a few random SLICES (vertical planes containing the view vector). In each slice only two numbers are needed, the horizon angles to the left and right, found by marching in screen space, because the cosine-weighted integral over the visible arc has a closed form. [S5 eq. 5 to 9]

For one slice, with `v` = unit vector to the camera, `phi` = slice angle, `n_p` = the normal projected on the slice plane, `gamma` = signed angle between `n_p` and `v`, `h1`,`h2` the horizon angles measured from `v` (`h1` negative side, `h2` positive side):
- inner integral per side: `I(h) = ( -cos(2h - gamma) + cos(gamma) + 2 h sin(gamma) ) / 4` [S5 eq. 7; the equivalent form `(cos n + 2h sin n - cos(2h - n))/4` appears in [S2]]
- slice visibility = `|n_p| * ( I(h1) + I(h2) )`; pixel visibility = mean over slices. [S5 eq. 9]
- the horizon is clamped to the normal hemisphere (horizon cosines start at `cos(n +/- pi/2)`, not at -1). [S2]

Why it is "ground truth": the weights are exact for a binary-visibility height field, so there is no ad-hoc falloff to "fix" over-darkening. The energy lost because real surfaces bounce light is put back afterwards with the multi-bounce polynomial (3.1.6). [S5 section 4]

#### 3.1.2 Passes, data layouts, formats
(all compute, 8x8 groups unless stated; formats respect 3.0)

| pass | reads | writes | notes |
|---|---|---|---|
| A. prefilter depths | `depth` (texture_depth_2d) | `vz_mip0..3` R32Float (4 storage views, one dispatch) | `view_z = near/depth` clamped; mip k = depth-weighted average of 2x2 of mip k-1 (below). XeGTAO uses 5 mips (0..4) [S3 `XE_GTAO_DEPTH_MIP_LEVELS` = 5] but needs 5 storage writes; default wgpu limit is 4, so write mips 0..3 in one dispatch (or 0..2 and 3..4 in two). Each thread covers a 2x2 block (dispatch = ceil(w/16) x ceil(h/16)) [S4]. |
| B. main | `vz_mip0..3` (textureLoad per mip), `normal_rough` (xyz world normal -> view space via `G.view`), noise | `ao_raw` Rgba8Unorm (rgb = bent normal *0.5+0.5, a = visibility/1.5), `edges` R32Uint (4 x 2-bit edge strengths) | skip sky (depth==0) and viewmodel (depth>=0.9) pixels: write visibility 1 |
| C. denoise (1 or 2 passes) | `ao_raw`, `edges` | `ao_tex` Rgba8Unorm (final, also read by forward through group 1 binding 5); intermediate pass ping-pongs a second Rgba8Unorm | XeGTAO final pass does the full blur; the intermediate pass uses beta/5 [S2] |

Depth mip weights [S2]: for the four source depths `d_i`, `w_i = saturate((d_max - d_i) * mul + add)` with a falloff radius of `0.75 * EffectRadius`; output `sum(w_i d_i)/sum(w_i)`; this biases mips toward the farther surface so thin foreground items do not dominate far samples. Sample mips with `textureLoad`, nearest, at `mip = clamp(log2(|offset_px|) - DepthMIPSamplingOffset, 0, 3)` [S2][S3]; DepthMIPSamplingOffset = 3.30 [S3] (2.0 visibly loses detail [S1]). With only mips 0..3, offsets beyond about 80 px fetch mip 3 instead of 4: slightly more bandwidth at very close range, identical look (our judgement).

#### 3.1.3 Constants (defaults; tune for a 1 to 2 m scale desert scene)

| constant | default | source | note |
|---|---|---|---|
| EffectRadius (world) | 0.5 m | [S3] | our suggestion: 1.0 m (High/Ultra), 0.75 m (Medium); larger radius = broader contact shadow, more cost at close range (our judgement). Far-field occlusion comes from probes. |
| RadiusMultiplier | 1.457 | [S3] | multiplies the radius before it is converted to pixels; compensates the missing thickness heuristic [S1] |
| FalloffRange (fraction of radius) | 0.615 | [S3] | samples between `R(1-f)` and `R` fade linearly toward the low horizon (not toward -1) [S1][S2] |
| SampleDistributionPower | 2.0 | [S3] | step positions `((step+u)/M)^p + s_min`; auto-tune found about 2.1 [S1]; denser samples near the pixel |
| ThinOccluderCompensation | 0.0 | [S3] | 0.7 in their showcase [S1]; costs a little; only if thin fences/wires cause dark halos (we have bars on containers: try 0.3 to 0.7) |
| FinalValuePower | 2.2 | [S3] | `vis = pow(vis, 2.2)`; "no physical basis, improved ground-truth matching" [S1] |
| minimum visibility | 0.03 | [S2] | clamp after the power |
| min step offset | 1.3 px | [S2] | `s_min = 1.3 / R_px`; avoids self-sampling |
| small-radius bias | `saturate((10 - R_px)/100) * 0.5` | [S2] | added to visibility when the screen radius is tiny, fades AO at distance |
| projected-normal-length fudge | `lerp(|n_p|, 1, 0.05)` | [S2] | |
| occlusion term scale | 1.5 | [S3] | stored value = vis/1.5 (headroom against 8-bit banding after the blur), consumer multiplies by 1.5 and saturates (behaviour per [S2] summary) |
| denoise: diagonal weight / leak | 0.425 (= 0.85*0.5) / threshold 2.5, strength 0.5 | [S2] | |
| edge detect | scale 1.25, tolerance 0.011 of centre depth, 2 bits/edge (value*2.9, rounded) | [S2] | |
| DenoiseBlurBeta | about 1.2 | NOT VERIFIED (not in the fetched text; recalled from the XeGTAO sample UI) | final pass uses beta, intermediate beta/5 [S2]; tune visually |
| DenoisePasses | 1 ("sharp") default; 2 if TAA is off | [S3] settings default 1; [S1] temporal noise only with TAA | |
| depth nudge toward camera | x 0.99999 (f32) | [S2] | avoids self-occlusion from precision |

Quality levels (slices x steps per side) from the kernel entry points [S4]: Low = (1, 2), Medium = (2, 2), High = (3, 3), Ultra = (9, 3). Samples per pixel per frame = 2 * slices * steps: 4, 8, 18, 54. NOTE the README of [S1] describes the presets slightly differently ("Low: 2 slices, 8spp; High: 3 slices x 6 samples = 18spp"); the High preset matches (18 spp); we follow the code mapping from [S4] for Low/Medium and expect the discrepancy to be a README imprecision. The original GTAO paper config was half resolution, 1 slice, 12 samples [S1][S5].

Tier mapping (our judgement): Kestrel `gtao_quality` low -> XeGTAO Low, medium -> XeGTAO Medium (+bent), high -> XeGTAO High (+bent).

#### 3.1.4 Noise: spatio-temporal Hilbert + R2 [S1][S3]
- Per pixel, two low-discrepancy numbers are needed: slice angle offset `nu_s` and step offset `nu_t`.
- Index: take `(x mod 64, y mod 64)`, map to a 6-level Hilbert curve index (0..4095) so that nearby pixels get nearby-but-different indices; add `288 * (frame mod 64)` as the temporal offset [S1]. The Hilbert walk: for level = 32,16,...,1: `rx=(x&level)>0, ry=(y&level)>0; index += level*level*((3*rx) ^ ry);` and when `ry==0` flip (`x=63-x,y=63-y` when `rx==1`) then swap x,y [S3 description]. Computing it in the shader costs about 7% extra; precompute a 64x64 R16Uint/R32Uint LUT at startup instead [S1].
- Then `noise = frac(0.5 + index * (alpha1, alpha2))` with the R2 constants `alpha1 = 1/phi2 = 0.7548776662`, `alpha2 = 1/phi2^2 = 0.5698402910` (`phi2` = plastic number 1.3247179572; R2 sequence of Roberts; constants derived by us, the use of R2 is from [S1]). R2 not R1 because two independent values are needed [S1].
- Rejected by XeGTAO: 4x4 tile + 6 rotations (the paper's), 2-channel blue noise, 3D blue noise (temporal overlap problems) [S1].
- Slice angle `phi_i = pi * (i + nu_s) / N`; screen direction `(cos phi, -sin phi) * R_px`; per-step jitter `u = frac(nu_t + 0.6180339887 * (i + M*step))` [S2].

#### 3.1.5 Main loop (pseudo, our words; constants from [S2])
```
pos   = view_pos(uv, vz0);   v = normalize(-pos);   n = view_normal;
R_px  = effect_radius * radius_mult / pixel_size_at(vz0);          // world radius -> pixels
if R_px < ~1.3: visibility = 1; return                              // too small to matter
for slice i in 0..N:
    phi = pi*(i + nu_s)/N;  omega = (cos phi, -sin phi) * R_px;     // screen dir
    d   = (cos phi, sin phi, 0);  d_perp = d - dot(d,v)*v;  axis = normalize(cross(d_perp, v));
    n_p = n - dot(n,axis)*axis;  len = |n_p|;
    cos_n = saturate(dot(n_p, v)/len);  ang_n = sign(dot(d_perp, n_p)) * acos(cos_n);
    hc0 = cos(ang_n + pi/2);  hc1 = cos(ang_n - pi/2);              // start at the low horizon
    for step in 0..M:
        s   = ((step + u)/M)^p + 1.3/R_px;   off = round(s * omega);
        mip = clamp(log2(|off|) - 3.3, 0, 3);
        dA = view_pos(uv + off, mip) - pos;   dB = view_pos(uv - off, mip) - pos;
        wA = saturate(|dA| * mulF + addF);   // mulF = -1/(f*R), addF = R(1-f)/(f*R) + 1, thin occluder: scale dA.z by (1+t)
        cA = lerp(hc0_low, dot(dA/|dA|, v), wA);   hc0 = max(hc0, cA);   (same for B -> hc1)
    h0 = -acos(hc1);  h1 = acos(hc0);   len = lerp(len, 1, 0.05);
    vis_slice = len * (I(h0) + I(h1));
vis = pow(sum(vis_slice)/N, 2.2);  vis = max(vis, 0.03)
```
Note the sign conventions of `h0/h1` follow [S2]; implement by following the structure exactly and validate with the tests in 3.1.12 rather than re-deriving signs.

#### 3.1.6 Bent normal and multi-bounce [S5][S2]
Bent normal (cosine-weighted mean visible direction), per slice, from the same horizons:
```
t0 = ( 6 sin(h0-n) - sin(3h0-n) + 6 sin(h1-n) - sin(3h1-n) + 16 sin n - 3( sin(h0+n) + sin(h1+n) ) ) / 12
t1 = ( -cos(3h0-n) - cos(3h1-n) + 8 cos n - 3( cos(h0+n) + cos(h1+n) ) ) / 12
local = ( d.x * t0, d.y * t0, -t1 )        // in the slice frame
```
Rotate `local` from the frame where the view vector is -Z to the actual view vector (Moller rotation), scale by `|n_p|`, accumulate over slices, normalise at the end. [S2][S5 eq. 20 to 21] Cost: about +25% [S1]. Store `bent*0.5+0.5` in rgb of `ao_tex`; denoise all four channels together [S1]. In the forward shader rotate to world with `inverse(G.view)`.

Multi-bounce (lost interreflection), applied to DIFFUSE INDIRECT only, never to direct light, with `A` = visibility and `rho` = surface albedo [S5 eq. 33, appendix B; fit to Monte Carlo with 3 bounces]:
```
a = 2.0404*rho - 0.3324;   b = 4.7951*rho - 0.6417;   c = 2.7552*rho + 0.6903;
A_ms = ((a*A - b)*A + c)*A          // G(A, rho) = a A^3 - b A^2 + c A
```
(Accuracy: error < 10% even in dark, bright-albedo cavities [S5 Fig. 4].) Use per-channel `rho` for coloured albedo (sand!), which gives warm brightening in creases. Max-error note: valid for the uniform-dome assumption; with KPB bounce already present, keep it (it only recovers energy lost to near-field interreflection) but if SSILVB (3.2) is on, switch it off to avoid double counting (our judgement).

Visibility cone for later use (3.6): `alpha_v = acos( sqrt(1 - A) )` where A is the visibility (A=1 -> 90 degrees) [S5 eq. 22].

#### 3.1.7 Denoiser [S2][S1]
Depth-aware blur on `(bent.xyz, vis)` using the 2-bit edge fields: for each neighbour, an edge weight in {0,1/3,2/3,1} from the packed byte; symmetrise by multiplying with the neighbour's matching edge; add a small leak term `leak = 0.5 * saturate(4 - 2.5 - sum(edges)) / 1.5` to each edge so isolated pixels still blur a bit; diagonals weighted `0.425 * product of the two adjacent edge weights`; centre weight = `DenoiseBlurBeta`; result = sum(w*AO)/sum(w). XeGTAO processes two horizontal pixels per thread from a 4x4 gather to halve edge work. A simpler 3x3 version of the same weights is an acceptable first implementation (our judgement). Edge detector: for centre depth `z`, neighbour deltas `d_k`; slope-corrected deltas from the opposite neighbours; `e_k = saturate(1.25 - min(|d|,|d_adj|)/(0.011 z))` [S2].

#### 3.1.8 Half resolution + bilateral upsampling (Low tier, or the SSILVB base)
Run prefilter at full res (cheap), main pass at (w/2, h/2) with the same constants but `R_px` halved, 1 slice, 2 to 3 steps/side; then upsample: for each full-res pixel gather the 4 nearest low-res texels, weight by `1/(|z_full - z_low| + eps)` (view depth), multiply by bilinear weights, normalise (our judgement; the paper uses a "bilateral reconstruction filter" over a 4x4 neighbourhood with uniform weights [S5 section 4.3]). The paper's own scheme: half-res buffer, ONE direction (12 steps total) per pixel, a spatial 4x4 noise tile reconstructed with the bilateral filter (16 directions) and 6 temporal rotations with an exponential accumulation buffer = 96 effective directions; 0.5 ms for the whole GTAO+GI on a PS4 at 1080p [S5]. XeGTAO instead spends the budget on more slices at full res and lets TAA accumulate [S1]. On Arc 140V half-res is only needed on Low.

#### 3.1.9 TAA interaction
- AO is consumed inside the forward pass, so TAA (step [10]) integrates AO noise together with colour; no separate AO history is needed. XeGTAO relies on exactly this: temporal noise index only when TAA is present, "temporal variance kept low so TAA does not treat noise as features" [S1].
- Therefore: `NoiseIndex = frame % 64` when TAA is on; `0` and `DenoisePasses = 2` when TAA is off (XeGTAO uses the frame index only with denoising enabled [S3]).
- Use the same jittered depth/matrices as the forward pass (they are identical by construction here).
- Disocclusion: AO noise reappears for a few frames behind moving props; acceptable; if visible, widen TAA clamp only for AO-heavy pixels (not worth doing first).

#### 3.1.10 Cost notes (est.)
XeGTAO High: 2.39 ms @1920x1080 on i7-1195G7 iGPU; 0.56 ms @1080p on an RTX 2060; 1.5 ms (Medium) / 2.2 ms (High) @1080p on a GTX 1050 [S1]. Our est. for Arc 140V @1920x1200: Low 0.45 to 0.8, Medium 0.65 to 1.2, High 0.95 to 1.6 ms, +25% with bent normals. Bandwidth is the limiter on shared-memory iGPUs: that is why the depth mip chain and f16 intermediates exist [S1]. Biggest levers, in order: slices x steps, bent normals off, half res, radius (large radii cost cache misses; [S6] observed this too), 16-bit mips.

#### 3.1.11 Pitfalls and how to recognise them
| artefact | cause | fix |
|---|---|---|
| bright halo or white fringe around props over a distant background | depth discontinuity treated as a continuous slope | falloff range + edge-aware denoise; thin occluder compensation 0.3 to 0.7 [S1] |
| dark halo beside thin poles/bars | height-field assumption (no thickness) | ThinOccluderCompensation; or SSILVB bitmask with constant thickness [S6 fig. 4, 11] |
| visible 64x64 or "dithered" pattern when TAA is off | Hilbert tile not temporally resolved | DenoisePasses = 2, NoiseIndex 0 |
| AO "swims" with camera motion | radius in screen space instead of world space | convert world radius to pixels per pixel depth (3.1.5) |
| over-dark creases on bright sand | missing multi-bounce | polynomial 3.1.6 with per-channel albedo |
| AO band around the viewmodel | weapon depth range [0.9,1] with its own FOV | skip depth >= 0.9 |
| speckle at 8-bit banding in flat shaded areas | 1.0 stored in 8 bit with a power | store vis/1.5, output Rgba8 and dither at the consumer if needed |
| AO missing on distant objects | radius < 1.3 px early-out | intended; probes carry far-field |

#### 3.1.12 Validation checklist (screenshots / debug views)
1. Flat plane: visibility = 1.0 everywhere away from edges (view the AO debug view, should be white).
2. Right-angle concave crease (floor meets wall), point exactly in the crease: cosine-weighted visibility = 0.5 before the power; with `FinalValuePower` 2.2 the debug value is about 0.22; with multi-bounce on a bright wall it rises.
3. Sphere on a plane: contact darkening widens with EffectRadius; no darkening ring at distance > radius * 1.457.
4. Camera strafing past a pole: no flicker band larger than 2 px with TAA on.
5. Turn TAA off: AO must be stable and band-free with 2 denoise passes.
6. Compare AO off / on / multi-bounce in a corridor of container interiors; shaded wall bases darken, not the whole wall.
7. Bent-normal debug view: smooth, points away from nearby walls, never flips across the surface normal hemisphere.
8. Timers: prefilter / main / denoise separately; main pass dominates.

### 3.2 Screen-space indirect diffuse on the AO pass (visibility bitmask, SSILVB)

Source basis: [S6] (paper), [S5] (HBIL background in the same family), [S14] (the idea of re-using the previous frame as the radiance source).

#### 3.2.1 Mechanism
Replace GTAO's two horizon angles by a 32-bit mask per slice. Hemisphere slice = `Nb` = 32 uniform angular sectors centred on the projected normal. Each depth sample is treated as a slab of constant thickness `t` along the view ray, covering the angular interval `[theta_f, theta_b]` (front angle at the sample; back angle at the point `s_f - v*t/|p|`...). All sectors at least half covered ("round criterion") are set at once with one shift/mask, O(1) for any `Nb`. [S6 section 3.1, algorithm 1]
```
theta_min, theta_max = sorted(theta_f, theta_b)
a = floor( (theta_min + pi/2)/pi * Nb );   w = ceil( (theta_max - theta_min)/pi * Nb );
mask_j = ((1 << w) - 1) << a                    // (rounding detail follows the "half covered" rule; verify in a test)
AO   += 1 - popcount(mask_slice)/Nb             // averaged over slices
```
Indirect diffuse (algorithm 1, line 23): at each sample j take the radiance `c_j` at that surface (direct lighting from the G-buffer in the paper), its normal `n_j`, direction `l_j` from the receiver to the sample; contribution
```
GI += c_j * dot(n_p, l_j) * dot(n_j, -l_j) * popcount(mask_j & ~mask_so_far) / Nb ;   mask_so_far |= mask_j
```
so only sectors not yet occluded by closer samples receive light; light passes behind thin surfaces; GI is then averaged over directions. [S6]
Directional ambient lighting: split the hemisphere into as many sub-regions as ambient samples, sample the environment at each sub-region centre and weight by its unoccluded fraction: better than a single bent normal for enclosed and multi-opening spaces. [S6 section 3.2, Fig. 8, 12] (We do not need this where the probe volume already stores directional visibility; GTAO bent normal is enough.)

#### 3.2.2 Parameters
- Sectors: 32 (fits a u32; fewer causes banding around thin objects). [S6]
- Thickness `t`: small constant. The paper's comparison used 1, 0.5, 0.25, 0.1 with radius 2 (Fig. 7); over-occlusion near thin objects is far more visible than light leaking behind thick ones, so prefer small; optional increase linear with distance to counter shrinking occlusion far away. Our default: 0.25 m (our judgement).
- Samples per side 8 to 16 with radius 0.8 to 3 m; 1 slice per pixel per frame, jittered over frames (the paper's benchmark). [S6 Table 1]
- Cost vs GTAO on an RTX 2080 at 1080p: 0.49 vs 0.51 ms (8 samples, r 0.8), 0.75 vs 0.77 (12, r 1), 0.95 vs 0.97 (16, r 1), 1.12 vs 1.13 (16, r 2 and 3): +0.01 to 0.02 ms for the bitmask, about 15 extra instructions per sample; denoise is a constant 0.3 ms at 1080p. [S6] So AO via bitmask is almost free vs GTAO; the GI part adds the per-sample colour/normal fetches.
- Our adaptation (our judgement): radiance source = PREVIOUS frame's final HDR reprojected with velocity (this gives multi-bounce for free and avoids a separate lighting pass; [S14] does the same: reproject the sample points into the previous frame and sample colour at a MIP that matches the scan sector width); normals from `normal_rough`; mask out viewmodel/sky; clamp each `c_j` to e.g. 4x the local mean before accumulation to stop fireflies from the sun-lit sand glints.

#### 3.2.3 Data and passes (Ultra only, `gi_quality = 2`)
1. `ssgi_main` at HALF res, writes `ssgi_raw` Rgba16Float (rgb indirect radiance, a = AO or bent info), reads depth mips (the GTAO view-depth mips), `normal_rough` (full res, point), previous HDR (mip chain needed: generate 4 mips with a cheap 2x2 box downsample pass; Rgba16Float storage OK).
2. Depth-aware bilateral upsample + 1 denoise pass (re-use the XeGTAO denoise with a 4-channel input).
3. In `ambient_light`: `indirect = probe_ambient(n) * AO_plain + ssgi.rgb * rho`; with `ao` = plain GTAO visibility (not multi-bounce).

#### 3.2.4 Failure modes (honest)
- Off-screen and hidden sources contribute nothing: bounce vanishes when the sand patch leaves the frame; indirect light flickers at screen edges while turning. Mitigation: probes are the base; SSGI is only an additive near-field residual faded by a 10% screen-edge mask (our judgement).
- Double counting with probes for sources inside the radius; limit radius to <= 3 m and weight 0.5 to 1.0 by taste.
- Single-layer depth: still a height field; bitmask + constant thickness greatly reduces but does not eliminate wrong occlusion behind wide objects. [S6]
- Temporal lag: colour comes from the previous frame; fast pans smear; the TAA clamp handles most.
- Cost is bandwidth-bound for large radii (observed in [S6]).

#### 3.2.5 Validation
Sun-lit sand patch next to a shaded wall: the wall must pick up warm light within 1 to 3 m, fading with distance; hide the patch behind a prop: light must vanish smoothly; compare SSGI on/off with probes on, expecting only a local colour/contrast gain, not a global brightness change; check no streaks along depth edges; sweep thickness 0.1 to 1 and confirm halo behaviour like [S6 Fig. 7].

### 3.3 Cheapest convincing bounce light with a movable sun: KPB (precomputed-transport probes), plus fallbacks

Source basis for the design pieces: ambient-cube probes and 3-fetch evaluation [S18][S12]; convex room volumes / priority volumes for leak control [S12]; per-probe leak visibility [S32]; precomputed sun/sky/local transport stored in a GI volume [S14]; radiosity architecture with a single-bounce feedback loop, cacheable output, staggered sun updates, convergence about 4 frames [S15]; linear-transport precomputation as the shipping AAA approach [S13]; DDGI details that transfer (backface rule, self-shadow bias, perceptual encoding, probe validity) [S7]; SH/ringing [S16][S17]. The exact combination below is our design (our judgement).

#### 3.3.1 Idea in four lines
1. Light transport is linear in the light. The static level never changes. Only the sun direction/intensity, the sky radiance and (slightly) props change.
2. So trace once on the CPU at load: what does each probe see (which surface patch, which fraction of its sky) and what does each patch see (is it in the sun at each time of day, how much sky).
3. At runtime, compute the radiance of each surface patch ("surfel") from sun + sky + last frame's probe light (multi-bounce feedback), then every probe is just a weighted sum of the radiance of the surfels it can see.
4. Shade pixels by a 3-fetch trilinear lookup of an ambient cube from the probe volume, multiplied by AO. Noise-free, no temporal filter, cost independent of scene complexity.

#### 3.3.2 Definitions
- Six faces `j` = +X,-X,+Y,-Y,+Z,-Z with normals `n_j`. Face weight `c_j(w) = (w . n_j)^2` if `w . n_j > 0`, else 0. For any unit `w`, `sum_j c_j(w) = 1`. [S18: the ambient cube weights its 6 colours by the squared normal components]
- Normaliser `K = integral over the sphere of c_j = 2*pi/3` (hemisphere integral of cos^2). Face value `A_j = (1/K) * integral L(w) c_j(w) dw` is a radiance-like quantity (README units: radiance = E/pi). With `N` uniform sphere rays: `A_j ~= (6/N) * sum_rays c_j(w_r) L_r`. For a uniform environment `A_j = L`, and the evaluation `A(n) = sum_j c_j(n) A_j` returns `L` (checked by us; also reproduces `L/2` for a horizontal normal under a half-sphere sky).
- Probe: a point in air. Stores, at bake time only: `V` = SH L2 (9 coefficients) of the "miss" indicator (1 for directions whose ray escapes the level, 0 otherwise), a scalar sky visibility per face `a_j` (unorm8 x 6), and a sparse list of `(surfel id, w_jk)` entries, `w_jk = (6/N) * sum_{rays hitting k} c_j(w_r)` (6 f16 per entry). Runtime-updated: the six `A_j` (RGB) in a 3D texture.
- Surfel: a cluster of static triangles (position, normal, area, albedo). Stores: albedo `rho` (per channel), its own `V` (SH L2) over the miss indicator, and sun-visibility samples per time slot.

#### 3.3.3 Bake (CPU, at load, rayon; no files)
Inputs: static level triangles with per-material mean albedo (from the albedo texture's top mip or the procedural material parameters, times vertex tint), level bounds, room AABBs from `kiln_procgen` (interiors are procedural and known), `sun_dir_at(time_of_day)` from the game.

1. Static BVH over level triangles (binned SAH, 2-wide is fine); ray API `closest_hit(o, d, tmax) -> (t, tri, backface)` and `any_hit` for sun rays. Target at least 20 to 40 Mrays/s on 8 cores for incoherent rays (our judgement). If `kiln_physics` already owns a static BVH, reuse it.
2. Surfels: cluster triangles by (voxel cell, normal octant): cell 2 m outdoors, 0.75 to 1 m inside room AABBs. Per cluster: area-weighted position, normal, albedo, total area. Expect 60k to 120k surfels (our judgement). Build `tri -> surfel` map plus a hash from (cell, octant) to surfel for resolving ray hits.
3. Surfel sky visibility: 128 uniform-sphere rays from a point 0.05 m above the surface (rays that point into the surface hit it and count as blocked); project the escape indicator to SH L2 (`V_b = (4pi/N) sum_miss Y_b(w)`), apply the ringing window (below).
4. Surfel sun visibility: for `S = 96` time slots over 24 h (only slots where the sun is above about -3 degrees), cast 3 jittered shadow rays per surfel from inside its footprint toward `sun_dir_at(slot)`; store the count 0..3 in 2 bits per slot (192 bits = 6 u32 = 24 B/surfel). Runtime blends the two neighbouring slots linearly, which gives soft transitions while scrubbing. 100k surfels x 96 x 3 = 29M cheap any-hit rays.
5. Probe volumes (all axis-aligned, world space; spacing is a parameter):
   - Outdoor volume: spacing 3 m (tunable 2 to 4), height band 0 to 20 m above terrain (our judgement), bounded to the play area; about 25k to 40k probes.
   - Interior volumes: one per room AABB (bunker rooms, container interiors), spacing 1 m (0.75 for containers), all packed into one atlas texture with 1-texel padding; about 5k to 15k probes in total.
   - Probe validity: cast the probe's rays; if more than 25% of rays are backface hits, the probe is inside a solid [S7: same 25% rule]; try to relocate along the vector to the nearest backface by up to 0.45 spacing [S7 uses an iterative offset along the closest backface vector]; else mark invalid. Invalid cells copy the nearest valid probe (`cell_src[cell]`), which is the "partial dilation so trilinear interpolation never reads garbage" requirement [S14] in cheap form.
   - Rays per probe `N = 384` (interiors 512): spherical Fibonacci set with a per-probe random rotation (seeded RNG, deterministic). Per ray: backface hit -> treated as dark and counted for validity [S7: backface hits contribute zero irradiance]; front hit -> surfel `k`, accumulate `c_j` into entry `(probe, k)`; miss -> accumulate into SH `V` and into `a_j`.
   - Keep the top `M = 48` entries per probe by total weight; renormalise kept weights so their sum equals the original hit weight (cap amplification at 1.5x) (our judgement). Distant hits (> 60 m) can use a coarser surfel level (merge surfels by factor 2 in each axis per distance octave) so far terrain costs few entries; optional optimisation.
   - SH ringing: visibility is binary with hard edges (doorways, window slits). Multiply the SH bands by a window before storing; a Hanning-style `sigma = (1.0, 0.75, 0.25)` for l = 0,1,2 is a reasonable start and a blur/ringing knob [S16 "Windowing": choice of window matters less than having the knob] (our judgement). After the runtime dot product clamp the result at 0.
6. Output packing (CPU -> GPU buffers, created once with `create_buffer_init`):
   - `surfel_geom[k]`: pos f32x3, area f32, normal oct-packed u32, albedo packed (3 x unorm8 + 1) u32 = 32 B.
   - `surfel_sky[k]`: 9 x f16 SH = 20 B padded to 24 B.
   - `surfel_sun[k]`: 6 x u32 = 24 B.
   - `probe_hdr[p]`: entry_offset u32, entry_count u32, `a_j` 6 x unorm8 = 2 u32, SH `V` 9 x f16 = 5 u32 (pad 6), grid cell coords u32 = 40 B.
   - `probe_entries[]`: `{surfel: u32, w: 3 x u32 (6 x f16)}` = 16 B each.
   - `cell_src[]` (u32 per grid cell), `volume_id` (R8Uint 3D, 4 m cells, 0 = outdoor).
7. Bake time (est., our judgement): probes 40k x 384 = 15M rays + surfel sky 100k x 128 = 13M rays + sun 29M any-hit rays = about 57M rays, plus BVH build. At 30 to 60 Mrays/s on 8 cores that is 1 to 2 s of ray work; allow 2 to 6 s total including BVH build, clustering and uploads. Run it on worker threads during the loading screen; verify with a timer. Memory (est.): surfel buffers about 8 MB, probe headers 1.6 MB, entries 40k x 48 x 16 B = 31 MB, textures about 10 to 20 MB: about 50 to 60 MB (the CoD:IW precedent is about 100k probes = 60 MB [S32]; Quantum Break 30 to 50 MB per level [S14]).

#### 3.3.4 Runtime (compute, after `sky.update_luts`)
P0 `gi_sky` (1 workgroup): from `sky_radiance(dir)` build the per-frame tables `F[j][b] = (1/K) * integral c_j(w) L_env(w) Y_b(w) dw` (RGB, 6 faces x 9 coefficients) by summing 256 Fibonacci directions; `L_env(w)` = `sky_radiance(w)` above the horizon and `G.ground_ambient` below it (this is the far-ground colour for escaping rays that point downward). 54 threads, trivial. The sun disc is NOT included (the sun is handled by the surfel sun term).

P1 `gi_surfel` (one thread per surfel, 64x1 groups): 
```
sun   = sun_illum.rgb * max(0, dot(n_k, sun_dir)) * vis_k(time) / PI
env   = sum_j c_j(n_k) * sum_b V_kb * F[j][b]             // sky + far ground, via SH dot product, clamp >= 0
ind   = ambient_cube(prev_probe_volume, pos_k + n_k * 0.5*spacing, n_k)   // 3 fetches, last frame's result
R_k   = albedo_k * (sun + env + 0.85 * ind)                // radiance leaving the surfel (Lambertian), f32 vec4
```
The 0.85 is the loop gain that damps the multi-bounce feedback; [S21] multiplies the multi-bounce term by a coefficient in [0,1] for the same reason; [S15] reports 4 frames or fewer to converge. Units: README says a white Lambertian surface lit head-on by illuminance E has radiance E/pi; `sun_illum` is that E, so `R = rho E cos / pi`. Cost: 100k threads, each 6 u32 bit-reads + ~20 MADs + 3 texture fetches: about 0.05 to 0.1 ms (est.).

P2 `gi_probe` (one 64-thread group per probe or one thread per probe-face): 
```
for face j in 0..6:
    acc = sum_b V_b * F[j][b]                                   // environment term
    for e in entries: acc += w_e[j] * R[surfel_e]               // bounce term
    texel(face j, probe cell) = vec4(max(acc, 0), a_j)          // alpha = static sky visibility of this face
```
Writes to `texture_storage_3d<rgba16float, write>` at `(f * (Nx + 2) + 1 + ix, iy, iz)`; probes at `ix = 0` and `ix = Nx-1` also write the replicated border texel so hardware trilinear never blends across faces (see layout below). Entries live in a storage buffer read sequentially; surfel radiance is a 1.6 MB buffer that stays in cache. Update schedule: all probes within 60 m of the camera every frame; others 1/8 per frame; every probe when the sun/sky changed by more than a threshold (scrubbing) (our judgement). Cost (est.): 40k probes x 48 entries x 6 faces: 11.5M weighted adds, 31 MB of entry reads per full refresh, about 0.2 to 0.35 ms for a full refresh on a bandwidth-limited iGPU; averaged 0.1 to 0.2 ms.

P2b `gi_fill` (only if cells without a valid probe exist): copy results into invalid cells from `cell_src`; fold into P2 by letting P2 write every cell that maps to its probe.

Volume texture layout (hardware trilinear, 3 fetches per pixel):
- 3D texture, format Rgba16Float, size `(6*(Nx+2), Ny, Nz)`: faces are packed along X with 1-texel replicated padding per face. A probe at integer cell `(ix,iy,iz)` has its face-`f` texel at `x = f*(Nx+2) + 1 + ix`. A continuous grid coordinate `g = (p - origin)/spacing` (probe `i` at `g = i + 0.5`) maps to `u = (f*(Nx+2) + 1 + g.x) / (6*(Nx+2))`, `v = g.y/Ny`, `w = g.z/Nz`, sampled with the existing linear-clamp sampler (`lin_samp`). (Same idea as [S12]'s three separate X/Y/Z volumes giving 3 samples; the exact packing in [S12] was not in the slide text, this layout is ours.)
- Face selection per axis by the sign of `n` (positive faces at f = 0,2,4, negative at 1,3,5): `A = n.x^2 * T(face_x) + n.y^2 * T(face_y) + n.z^2 * T(face_z)` [S18 listing 1: 6 vertex / 11 pixel-shader instructions; [S12]: 3 samples]. The alpha channels combined the same way give the static sky visibility `a(n)`.
- Query position: `p' = p + bias`, `bias = (0.2*n + 0.8*v) * 0.75 * spacing * 0.3` is the DDGI self-shadow bias (0.2/0.8/0.75/0.3 from [S7 eq. 2]); keep it, it also reduces wall leakage in a plain grid.
- Volume choice: sample the `volume_id` R8Uint texture (textureLoad) at `p / 4 m`; id 0 = outdoor volume, otherwise the interior atlas entry with its origin/spacing from a uniform array. Pixels near a room boundary (< 0.5 m outside its AABB) blend outdoor and interior results (feather like the plane blends of [S12]) (our judgement). Rooms are the "convex shaped volumes" of [S12]: this hard assignment is the main leak control (wall thickness 0.2 to 0.3 m is far below the 1 to 3 m probe spacing).

Shading (`ambient_light(n, v, s, ao)` replacement) for `gi_quality >= 1`:
```
bent  = ao_tex.bent_world (if available) else n
A_dif = probe_ambient(world_pos, bent)                       // radiance-like E/pi
diffuse_ind = s.diffuse * A_dif * ao_ms                      // ao_ms: GTAO visibility with the multi-bounce polynomial (3.1.6)
spec_env    = see 3.6 (sky radiance x directional sky visibility x specular occlusion, blended toward the probe cube for rough surfaces)
```
Do NOT add the old hemisphere ambient on top (it would double count). `s.diffuse` already contains the (1-F) weighting per README.

Cost at shading (est.): 3 Rgba16F trilinear fetches per pixel + 1 volume-id load + ~20 ALU: about 0.15 to 0.3 ms at 1920x1200 on Arc 140V (the CoD:IW probe lookups were 0.2 to 0.4 ms on console [S32]). Total KPB: about 0.35 to 0.65 ms (est.).

#### 3.3.5 gi_quality tiers
- 0 (Low/Medium): analytic fallback (3.3.7). Optional bake of `a_j` only, no P1/P2: the same bake but only the miss/SH part (about 0.1 s), runtime P0 + one cheap pass that writes the environment term (no entries), cost about 0.02 ms. Gives dark interiors and sky-facing walls without any transport.
- 1 (High): P0 + P1 + P2 as above.
- 2 (Ultra): tier 1 + SSILVB (3.2); optional ray-query experiments (3.7).

#### 3.3.6 Extensions that are cheap once the base works (not required)
- Lamp bounce: inject up to L nearby point/spot lights into `R_k` (inverse-square, no shadow) only for surfels flagged to the same room AABB as the light (avoids wall leaks); gives warm lamp fill in containers. No source; our judgement; test for leaks.
- Moving sun shadows from dynamic props on bounce surfaces: replace the baked sun bits for surfels within the cascade range by a shadow-map lookup of the surfel centre (cost: 100k lookups) or the ray-query shadow rays of 3.7.
- Albedo from textures: baked average per cluster is fine; Unity bakes a single gray albedo assumption (default value not stated) for sky occlusion and it is acceptable [S27]. Ours is better (coloured sand), keep it per channel.

#### 3.3.7 Fallback for Low (option e): analytic ground bounce, no baking
- A sun-lit ground plane of albedo `rho_g` has radiance `L_g = rho_g * (E_sun * max(0, sun_dir.y) + E_sky_up) / pi` where `E_sky_up` = `pi * sky_radiance(up)` is a coarse sky irradiance. A surface with normal `n` sees an infinite ground plane through the lower hemisphere: irradiance fraction `(1 - n.y)/2` (exact for an infinite plane), i.e. `A_bounce(n) = L_g * (1 - n.y) / 2` (our derivation).
- Practical form: make `G.ground_ambient` (already a hook input for the hemisphere ambient) equal to `L_g` computed from the real sun and sand albedo each frame instead of a constant, then `ambient = lerp(ground_ambient, sky_ambient, 0.5 + 0.5 n.y)` produces exactly the (1-n.y)/2 weighting. Multiply by AO (multi-bounce). This is the cheapest 70 to 80% of the "warm bounce into shaded walls" look and it is what Low must ship. It ignores shadowed ground (bounce stays bright inside shadows) and interiors; the baked sky-visibility scalar (3.4) multiplies the result inside buildings (our judgement).
- Check how `sky.rs` currently sets `ground_ambient`; if it is a constant, this alone fixes much of the flatness.

#### 3.3.8 Pitfalls and how to recognise them
| artefact | likely cause | fix |
|---|---|---|
| bright or dark blotches floating in the air near walls | probe inside geometry or relocated wrongly | validity rule (25% backfaces), relocation, copy nearest valid; debug view of valid probes |
| outdoor light leaking into bunkers (bright floor strip behind the doorway wall) | probes straddling thin walls | room volumes + priority; interior spacing 1 m; boundary feather 0.5 m; query bias; if still visible, add per-probe axis connectivity bits (6 x 8-bit free distance along +-x,y,z; CoD:IW stores 15 values x 8 bit per probe for the same purpose [S32]) and manual 8-corner weighting only for flagged cells |
| ring/halo or negative-looking dark rim around sunlit doors in the sky term | SH L2 ringing of the visibility function | stronger window, clamp after dot product |
| sun-bounce "pops" when scrubbing time | slot interpolation of 1-bit visibility | already 2-bit + linear blend; increase slot count to 144 or add 3 rays more |
| feedback brightens indefinitely / flicker | loop gain >= 1 | gain 0.85 (and albedo capped at 0.9); check `R_k` never exceeds `E/pi` scale |
| pixelated 3 m cells visible on smooth ground | grid aliasing, no normal-mapped detail | by design low frequency; AO and SSGI add detail; keep spacing <= 3 m near the player |
| props still look floaty | probe light is smooth; props need contact | GTAO + spec occlusion; consider a contact-shadow blob only if needed |
| dynamic prop in sun does not darken the sand's bounce | bounce uses static sun bits | acceptable; use 3.7 R1 if it matters |
| f16 overflow in the probe texture | radiance units too large | pre-multiply by exposure scale or clamp to 60000 |

#### 3.3.9 Validation checklist
1. Furnace test: uniform sky `L`, sun off, all albedo 1, the open ground infinite: every probe face should equal `L` above the ground and `rho * L` toward the ground for albedo `rho` (test with `rho = 0.5`, tolerance 5%).
2. Sand bounce oracle: infinite flat sand of albedo `rho`, sun elevation giving `s_y = sun_dir.y`, no sky. At the base of a tall vertical wall the face toward the sand should read `rho * E * s_y / (2*pi)` (the floor fills half the face's cosine lobe: `L_g/2`, `L_g = rho E s_y / pi`), within 10% (end effects at the 3 m probe grid).
3. Scrub time of day from -5 to +20 degrees to 90 and back: a debug view "probe cube +Y/-Y/+X" must change smoothly, no jumps larger than 1% between consecutive frames at 1 degree steps; shaded wall colour should warm up at golden hour.
4. Thin-wall leak test: a 0.25 m wall between a sunlit sand patch and an interior probe volume; interior ambient must not show the sand colour.
5. Convergence: switch the sun from 0 to full intensity; two-bounce light (sand -> wall -> floor) reaches 95% within 4 to 6 frames [S15].
6. Debug views to add: valid-probe mask, probe cube per face as coloured spheres, `a_j` sky visibility, bounce-only (diffuse_ind with sun off), env-only.
7. Timers: P0, P1, P2, shading fetch cost (toggle `gi_quality`).

### 3.4 Sky visibility and directional occlusion for the ambient term

Source basis: [S27] (ships baked sky occlusion + optional sky direction + runtime sky colour), [S19] (SDF cone sky occlusion: the dynamic alternative and its true cost), [S14] (sky light transport stored in the GI volume), [S5] (bent normal, visibility cone, near-field min far-field rule), [S12] (room volumes).

#### 3.4.1 What to use for which scale
| scale | representation | source | where |
|---|---|---|---|
| < 2 m (contact, creases, under props) | GTAO visibility + bent normal | [S5][S1] | per pixel, runtime |
| 1 to 20 m (rooms, under overhangs, cliff walls) | probe SH L2 "escape" function + per-face scalar `a_j` (baked, sky colour dynamic) | [S27] (scalar + optional direction) ours: L2 | probe volume, baked at load |
| large statics, mesa shadowing the valley | included in the same probe rays (rays escape or not) | - | free |
| dynamic props (crates, vehicles) | not represented beyond GTAO; capsule shadows (not read) are the known answer if needed | gap | - |
| sun/sky colour | dynamic tables `F[j][b]` from `sky_radiance` | ours | per frame |

Combine near and far by the minimum, as the paper does: "compute near-field occlusion with GTAO and combine with baked far-field occlusion by taking their minimum" [S5 section 4.3]. In `ambient_light`: the probe cube already contains the far-field occlusion; apply the GTAO term as a multiplier but with the radius kept <= 1.5 m so the two do not both darken the same creases (our judgement); if corners look too dark, switch the sky part to `min(ao, sky_vis_scalar)`.

#### 3.4.2 Interior darkness without tracing
The sky term for a pixel inside a bunker is `sum_j c_j(n) sum_b V_b F[j][b]`: `V` is the probe's escape SH, which is almost zero inside a room whose only opening is a door, so the sky contribution vanishes by itself; the sunlit floor patch near the door enters through the bounce entries instead. A single scalar `a(n)` (3 fetches' alpha) gives the cheap value used by Low and by specular occlusion.

#### 3.4.3 Bent-normal cones
A pixel's visibility cone: axis = bent normal `b`, half-angle `alpha_v = acos(sqrt(1 - A))` with A the GTAO visibility (A=1 -> 90 degrees, A=0 -> 0) [S5 eq. 22]. Use it (a) to fetch the probe cube along `b` instead of `n` (Landis' bent-normal lookup, [S5] section 5 shows it is a good cheap approximation with a pre-filtered probe), (b) for specular occlusion (3.6). In [S5]'s measurements the bent-normal fetch from a prefiltered probe equals the cost of plain AO (357 cycles, 8 VGPR on GCN) and gave low error; a 9-coefficient SH evaluation with the paper's zonal-harmonic projection doubled the cost (642 cycles) but cut error most [S5 Table 1, Fig. 12]. For us the ambient cube is the prefiltered probe, so use `bent`.

#### 3.4.4 Why not dynamic SDF sky occlusion
[S19]: 9 cones per pixel, 10 m maximum occlusion distance, cones traced at 1/8 resolution per dimension, bilateral upsample, 4x temporal supersampling; 3.44 ms for the whole distance-field-lighting pass on a Radeon 7870 at 1080p (3.7 ms on PS4). Too costly for Arc 140V; but the SAME idea evaluated per PROBE (a few thousand cone traces, once at load against a CPU SDF) is what the bake in 3.3.3 does with plain rays.

#### 3.4.5 Unity APV as the shipping precedent
Baked per-probe sky occlusion (one scalar by default; optional stored direction to the sky which they note causes seams since directions are not interpolated) times the runtime ambient-probe colour, updated cheaply when the sky changes; gray albedo override for the baked bounces; documented large cost when the skybox itself must be re-captured (`UpdateEnvironment`) [S27]. Our L2 SH + per-frame `F` tables are the same factorisation but handle a strongly directional golden-hour sky.

#### 3.4.6 Validation
Walk from open sand into a bunker through a doorway: ambient brightness should fall monotonically with depth into the room, with sun patches on the floor lighting the near wall warmly. A bright sky at zenith vs dim horizon should tint upward-facing vs sideways-facing surfaces differently. At night (sun below horizon), ambient equals the sky colour times visibility only, no bounce.

### 3.5 Screen-space reflections (stochastic GGX, Hi-Z, previous-frame colour)

Source basis: [S22] (pipeline and numbers), [S23] (parameters of a screen-space ray tracer), [S24] (production pass structure), [S25] (VNDF), [S14] (previous-frame colour, interleaved search), [S26] (SSR + specular occlusion), [S30]/[S31] (Intel hardware notes).

#### 3.5.1 What is affordable
- Reference costs: Frostbite testbed, PS4, 1600x900, 1 ray per half-res pixel + 4 resolve samples, bias 0.7: 2.19 ms for all pixels reflective; 2 rays + 4 resolve (8 effective samples) 3.34 ms; 4 rays + 1 resolve 4.41 ms [S22]. Quantum Break (Xbox One, 720p): SSR 0.5 ms, SSR occlusion 0.8 ms, LSAO 1.4 ms [S14]. McGuire's linear tracer: 25 iterations of the inner loop at 1920x1080, one ray per pixel: 1.2 ms on a GeForce Titan, 6.4 ms on a GT 650M [S23].
- Our est. (1920x1200, Arc 140V, similar class to the PS4): full coverage would be about 2 to 2.5 ms. The way to fit 0.6 to 1.0 ms at High is coverage: shoot rays only for pixels with roughness <= 0.35 (wet metal, polished floors, containers' glossy paint), typically 15 to 30% of the screen (our judgement), half-res rays, no separate temporal pass (TAA integrates it). Ultra: roughness <= 0.6, own temporal, about 1.5 to 2.2 ms.
- The tracing method: Hi-Z for smooth surfaces (long rays, few iterations); linear/cheap marching for rougher rays is also reasonable [S22 classifies rays that way] but then thin objects are skipped. With the roughness gates above only Hi-Z is needed.

#### 3.5.2 Resources and passes
| pass | detail |
|---|---|
| S0 Hi-Z | R32Float pyramid of the prepass depth, mip 0 = depth, mip k = MAX (reverse-Z: the nearest surface) of the 2x2 below; build with dispatches writing up to 4 mips each (storage limit 4); about 9 to 11 levels at 1920x1200 [S24 builds 7 mips with a single-pass downsampler; any count >= 6 works]. About 0.1 ms. |
| S1 classify | per 8x8 tile: any pixel with `roughness <= cut` and not sky/viewmodel -> tile active; write a compact list of active tiles (storage buffer with atomic counter) + `dispatch_workgroups_indirect` args [S24 does tile classification and ray lists]. First version may skip compaction and early-out per tile. |
| S2 trace | half-res: one ray per 2x2 quad, the pixel inside the quad chosen by a per-frame rotating, jittered pattern [S22: spread targets to hide 2x2 noise from TAA]. Outputs `ssr_hit` Rgba16Float: xy = hit uv, z = hit depth, w = pdf (or 0 = miss). |
| S3 resolve | full-res: for each active pixel, 4 (High) or 6 (Ultra) neighbouring half-res rays; read the previous-frame HDR at the reprojected hit with a roughness/distance dependent mip; write `ssr_tex` Rgba16Float: rgb = radiance, a = confidence. |
| S4 temporal (Ultra) | reproject with the reflection-hit depth (parallax-correct) and clamp to the 3x3 neighbourhood colour box (YCoCg), as TAA does [S22]. |
| forward | in the specular environment term replace the fallback by the SSR (below). |

Textures: `hiz` R32Float with mips; `ssr_hit` Rgba16Float (half res, 8 B/px = 2.3 MB); `ssr_tex` Rgba16Float (full res, 18 MB, or half res + bilateral if bandwidth-bound); `hdr_prev` Rgba16Float (see 2.3 item 5). All within the formats of 3.0.

#### 3.5.3 Ray generation: GGX visible-normal sampling [S25]
Per active pixel build a tangent frame from the (shading, if available) normal; `Ve` = view vector in that frame; `alpha = roughness^2` (README stores perceptual `roughness`; check whether the shading code squares it). Listing (our words, from [S25] listing 1):
```
Vh   = normalize(alpha * Ve.xy, Ve.z);   T1 = (Vh.x^2 + Vh.y^2 > 0) ? normalize(-Vh.y, Vh.x, 0) : (1,0,0);  T2 = cross(Vh, T1)
r = sqrt(U1);  phi = 2 pi U2;  t1 = r cos(phi);  t2 = r sin(phi);  s = 0.5 (1 + Vh.z);  t2 = (1 - s) sqrt(1 - t1^2) + s t2
Nh = t1 T1 + t2 T2 + sqrt(max(0, 1 - t1^2 - t2^2)) Vh;   Ne = normalize(alpha * Nh.xy, max(0, Nh.z))
L  = reflect(-Ve, Ne)
```
`pdf(L) = D_V(Ne) / (4 (V . Ne))`; the Monte Carlo weight with VNDF sampling collapses to `F * G2 / G1` (in [0,1], low variance) [S25 eq. 17 to 19]. This replaces the plain GGX importance sampling used by Frostbite, which [S22] lists VNDF as "to try". Discard samples with `dot(L, N) <= 0` and resample up to 2 times, else mark a miss [S22: samples below the surface are regenerated]. `U1, U2` from the Hilbert/R2 noise of 3.1.4 with a different temporal offset (our judgement).

#### 3.5.4 Hi-Z traversal (reconstructed; reverse-Z; our judgement based on [S22][S24] descriptions)
Because `depth = near / z` is affine in screen space (3.0), the ray is a straight line in `(u, v, depth)`. Setup: view-space start `P0` (pixel position, nudged toward the ray by 1 texel to avoid self hits) and end `P1 = P0 + L * min(maxDist, to_near_plane)`; project both to `(uv, depth)`; `D = P1 - P0` in that space. Stackless walk [S22]:
```
level = 0 (or start at 1 for rough rays); t = 0
repeat up to MAX_IT:                                   // High 40, Ultra 64 (our judgement); linear marches used 25 steps at full quality [S23]
    cell = floor(uv * size(level));  z_near = hiz[level][cell]   // MAX depth in the cell = nearest surface
    t_exit = distance along the ray to the cell boundary in uv
    ray_depth_at_entry = depth(t) ; ray_depth_at_exit = depth(t_exit)
    if ray is in FRONT of z_near over the whole cell segment (reverse-Z: both depths > z_near):   // no hit possible
         t = t_exit (+epsilon);  level = min(level + 1, maxLevel)
    else:                                              // ray dives behind the nearest surface inside this cell
         t = t at the crossing of the plane depth = z_near (or entry if already behind);  level -= 1
         if level < 0: -> candidate hit at level 0 pixel: accept if ray_depth >= surface_depth_at_pixel_in_view_z_terms - thickness
              (ray passes behind by less than `thickness`), else treat the ray as passing behind the surface: step to the next pixel and continue at level 0
    stop on: leaving the screen, depth <= 0 (ray to infinity: sky miss), t > 1, iteration limit
```
Thickness (single-layer depth buffer): `thickness = 0.05 m + 0.02 * view_z` (our judgement); [S23] says to match the expected object thickness, a near-infinite value is also reasonable. Reject hits whose geometric normal faces the ray (`dot(n_hit, L) > 0`: hit a back face) and rays whose direction points back toward the camera at grazing angles (`L.z_view > 0` in a view frame where the camera looks along -Z) (our judgement). `normal_rough` supplies the hit normal.

Ray interleaving/neighbour cooperation [S14]: in a compute pass neighbouring pixels with nearly equal ray origin/direction can share the search by interleaving sample distances and taking the nearest hit distance (replace only the hit distance, keep each pixel's own ray, to avoid box artifacts). Optional optimisation.

#### 3.5.5 Colour fetch, confidence, resolve
- Hit colour: reproject the hit point to the previous frame with the velocity at the hit pixel (static background 0, README) and read `hdr_prev`. Mip level from the cone footprint: a log-fit of roughness, hit distance and elongation, with the filter bias 0.7 matching the sampling bias [S22]; at grazing angles shrink the cone: `cone_tan *= lerp(saturate(NdotV * 2), 1, sqrt(roughness))` [S22]. [S14] uses the mip `roughness * hit distance`. Start with `mip = clamp(log2(1 + roughness * hit_dist_px * 0.7), 0, 5)` (our judgement).
- Neighbour reuse (resolve): each pixel combines the hit points of nearby rays, assuming the same visibility, weighting each by `BRDF(V, L_k) * cos / pdf_k` and normalising by the sum of weights; without normalising the BRDF/pdf spikes give worse results than no reuse [S22]. Add depth/normal similarity weights (our judgement).
- Do not multiply by the split-sum factors in SSR: store pure radiance, and let the forward shader apply `F0 * dfg.x + dfg.y` as for the environment (the Frostbite pipeline multiplies pre-integrated FG after the temporal filter to cut smearing and noise [S22]).
- Confidence `a` = hit validity x screen-edge fade (smoothstep over the outer 8% of the screen) x roughness fade (smoothstep(cut - 0.1, cut, roughness) inverted) x distance fade x not-back-face (our judgement).
- Miss or low confidence -> fallback environment (3.6).

#### 3.5.6 Compose in the forward shader
```
spec_ibl = env_fallback(R, rough) * spec_occ                  // sky radiance x directional sky visibility, probe cube for rough (3.6)
spec_ssr = ssr.rgb                                           // already visibility-correct where it hit
spec_L   = mix(spec_ibl, spec_ssr, ssr.a)
spec     = spec_L * (F0 * dfg.x + dfg.y) * s.energy_comp
```
SSR returns what the surface really sees (occlusion included), so `spec_occ` applies to the fallback only; but a SSR hit still needs the AO of the reflecting pixel's neighbourhood? No (the hit radiance already has it).

#### 3.5.7 Pitfalls and artefact recognition
| artefact | cause | fix |
|---|---|---|
| reflections slide/smear when the camera moves | colour from the previous frame, reprojected by the surface velocity instead of the reflected hit velocity | reproject the hit with the velocity at the hit pixel; Ultra temporal uses reflection depth [S22] |
| missing parts / ray "leaks" behind thin props | single-layer depth, thickness too large/small | thickness heuristic above; reduce MAX_IT only after checking |
| double reflection edge / bright rim at the screen border | edge fade missing | edge fade; fall back to sky radiance |
| 2x2 grid-like noise | quad-shared rays | jitter pixel within quad per frame; TAA; [S22] |
| mirror-flat reflections on normal-mapped metal | prepass has only the geometric normal | foundation item 6 (shading normal for glossy materials) or accept for subtle normal maps |
| reflections ignore the roughness texture | prepass stores the roughness FACTOR only | same fix; alternatively gate SSR by factor only |
| fireflies from bright small highlights | tiny bright texels at 1 ray/px [S22 lists it as a known limitation] | clamp hit radiance to e.g. 8x the local average, larger mip at high roughness |
| black reflections inside bunkers | SSR miss -> sky fallback without occlusion | apply the probe's directional sky visibility (3.6) |
| reflection of things not yet visible last frame | previous-frame colour | accept; fade by hit-depth consistency check between current and previous depth if budget allows |
| Hi-Z "hits" the sky or far plane | reverse-Z depth 0 | treat depth == 0 as sky, return the sky miss |

#### 3.5.8 Validation checklist
1. Mirror floor (roughness 0.02) in front of a coloured wall: reflection geometry correct, position/size match a planar reference.
2. Roughness sweep 0.05 .. 0.6 across a metal sheet: blur grows monotonically, contact hardening visible, energy stable (compare average brightness with SSR off + sky fallback at roughness 0.6).
3. Camera strafing and rotating: no ghost trails longer than 3 frames behind moving props.
4. Debug views: SSR confidence (white = hit), ray-step heat map (iterations used); the heat map shows where MAX_IT is hit.
5. Rays that exit the screen show sky/probe fallback seamlessly (no hard line at the border).
6. Timers per pass; verify High stays <= 1 ms with a glossy floor filling half the screen (worst case for classification).

### 3.6 Specular occlusion and reflection occlusion from AO / bent normals

Source basis: [S26] (Frostbite function), [S5] (GTSO: principled cone model + tabulation), [S22]/[S14] (SSR handles real occlusion where it hits).

1. Why AO is the wrong scale for glossy surfaces: AO is a cosine-lobe (wide) visibility; a glossy lobe is narrow, so the same geometry occludes a mirror completely or not at all; for a perfect mirror visibility is binary. [S26 4.10.2]
2. Cheap baseline (Low..High): Frostbite empirical function [S26 listing 26]:
```
spec_occ = saturate( pow(NdotV + AO, exp2(-16 * roughness - 1)) - 1 + AO )
```
For roughness 1 it returns AO unchanged; for smooth surfaces it weakens occlusion at normal incidence and strengthens it at grazing angles. The README says the forward shader already applies a Lagarde specular occlusion from AO; make sure it uses the GTAO `ao_tex` visibility (not multiplied by vertex alpha / material AO twice) and that the horizon occlusion (Jimenez) stays on.
3. Principled model [S5 sections 6, 7]: `S(x, wo) = (1/C_V) * integral V(x,wi) f_r(wi,wo) <n,wi>+ dwi`; with visibility as a cone around the bent normal `b` with half angle `alpha_v = acos(sqrt(1 - A))` [eq. 22] and the specular lobe as a cone around the reflection `R` with half angle from roughness (`alpha_s = acos(u^(1/(p+2)))`, Phong power `p`, `u = 0.01` fitted by them; 0.244 in Uludag's fit [S5 appendix C]); GTSO bakes `S` into a 4D table over (alpha_v, angle(b,R), roughness, view angle) at F0 = 0.04, 32^4 entries in BC4 [S5]. Everything is a function of the bent normal, AO, roughness and view angle, so it uses only what the GTAO pass already writes.
4. Our recommended implementation by tier (our judgement):
   - High: `spec_occ = lagarde(NdotV, A, rough) * cone_overlap` with the cone overlap computed analytically from `alpha_v` (from `A`), `alpha_s` (from roughness via `p = 2/alpha^2 - 2`, `alpha = rough^2`), and `theta = angle(R, b)`: `overlap = 1` if `theta <= alpha_v - alpha_s`; `0` if `theta >= alpha_v + alpha_s`; otherwise a smoothstep between, scaled by `min(1, (1 - cos(alpha_v)) / (1 - cos(alpha_s)))`. This is a crude stand-in for the exact spherical cap intersection in [S5] appendix C (not fully read); validate against the Ultra LUT.
   - Ultra: compute the GTSO 4D table at load in code (16^4 to 32^4 entries; each entry = a small Monte Carlo of `V_cone * f_r * cos` over GGX with 64 to 256 samples, normalised by the unoccluded integral; 65k entries x 128 samples is about 8M evaluations, well under a second on 8 cores) and upload as a 3D/2D-array R8/Rgba8 texture (BC4 is not available without an encoder; use an R8Unorm sampled texture: 32^4 = 1 MiB, 16^4 = 64 KiB, laid out as a 3D texture with the 4th axis as a manual lerp between two fetches).
5. Sky fallback occlusion for reflections inside buildings (the black/bright reflection problem): `sky_vis_dir(R) = sum_j c_j(R) * a_j` from the probe volume alpha channels (3 extra fetches only when the pixel uses the fallback), widened with roughness by blending toward `a(n)`; multiply the sky-radiance fallback by it. Inside bunkers this kills sky reflections; for rough metal inside use the probe cube `A(R)` itself (warm light) rather than sky radiance: `env = mix(sky_radiance(R) * sky_vis_dir(R), A_probe(R), smoothstep(0.4, 0.9, rough))` (our judgement).
6. Horizon occlusion (reflection vector below the geometric horizon): already in the shader [README]; keep.
7. Validation: (a) a glossy sphere in a corridor: the sky reflection is absent where a wall blocks it, and the transition is smooth in roughness; (b) a chrome container door in a bunker doorway: reflection of the bright outside visible only where the door opening is; (c) compare against a path-traced-style reference is out of scope: use the furnace test (uniform sky, white surface: spec_occ = 1 when A = 1 for all roughness) and a monotonicity check (spec_occ non-increasing as A decreases).

### 3.7 Ray-query experiment (Ultra only, measure before committing)

Facts: wgpu 31 exposes inline ray queries behind `Features::EXPERIMENTAL_RAY_QUERY` (Vulkan only, native only), which also enables acceleration structures; you must set `DeviceDescriptor::experimental_features` to the `unsafe { ExperimentalFeatures::enabled() }` token and write `enable wgpu_ray_query;` at the top of WGSL; ray tracing pipelines are not implemented (naga supports ray queries only); no BLAS/TLAS refit (rebuild only; a BLAS must be built before or with the TLAS that uses it); compaction available for BLAS; only 24 bits of instance custom data [S28][S29 tokens.rs, features.rs]. The target machine exposes `VK_KHR_ray_query`, `VK_KHR_acceleration_structure` and `VK_KHR_ray_tracing_pipeline` on Mesa 26.3.1 ANV for "Intel(R) Graphics (LNL)" [L1]. Intel guidance (Xe-HPG; Xe2 not covered): ray queries are synchronous (no thread-sorting unit), divergent traversal stalls the wave, avoid groupshared memory and barriers in ray-query shaders, rebuild the TLAS every frame instead of updating, `PREFER_FAST_TRACE` and compaction for static BLAS, flatten geometry into few large BLASes (up to 2x) [S30]. The cost of ray queries on Arc 140V is unknown; no source gives Mrays/s.

Plan:
1. Microbenchmark (1 hour): static level in one BLAS (PREFER_FAST_TRACE, compacted), 1 instance TLAS. Dispatch (a) 1M coherent primary rays, (b) 1M random hemisphere rays from surface points, (c) 100k sun any-hit shadow rays. Record ms for each with the engine's timestamp timer. Decision thresholds (our judgement): adopt (c) if <= 0.1 ms; adopt a per-pixel reflection-miss ray (1 ray for 20% of pixels, about 0.5M rays) only if <= 0.4 ms; adopt DDGI-style probe tracing (8k probes x 64 rays = 0.5M rays) only if <= 0.4 ms, and then compare its quality with KPB.
2. R1 (most promising): per-frame sun visibility of the 100k surfels by ray query, including dynamic props in a per-frame TLAS (props only, small), replacing the baked sun bits for dynamic-prop shadows on bounce surfaces. 100k any-hit rays.
3. R2: SSR misses (roughness <= 0.3) fall back to a ray-query hit + simplified shading (sky radiance on miss, surfel radiance `R_k` on hit via the hit triangle's surfel id; surfel radiance already exists from P1) instead of sky/probes. That reuses KPB data and gives off-screen reflections of sunlit sand/walls.
4. Not recommended: replacing the baked transport with full DDGI ray tracing: more cost, noise/hysteresis lag and leak handling [S7] for no gain on a static level.

### 3.8 WGSL skeletons (small, our own; names follow the README conventions, shapes are to be adapted)

These are the pieces that are easy to get subtly wrong. They are short on purpose; the loops (GTAO main, Hi-Z walk) follow 3.1.5 and 3.5.4.

```wgsl
// --- reverse-Z infinite depth -> view space (uses the JITTERED inv_proj; camera_pos.w = near) ---
fn view_z_from_depth(d: f32) -> f32 { return G.camera_pos.w / max(d, 1e-8); }       // d = 0 is infinity (sky): skip before calling
fn view_pos_from(uv: vec2f, z: f32) -> vec3f {                                      // z = positive view distance
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);                            // y flip: uv origin top-left
    let h = G.inv_proj * vec4f(ndc, 1.0, 1.0);                                      // a point on the near plane (reverse-Z: ndc.z = 1)
    return (h.xyz / h.w) * (z / G.camera_pos.w);                                    // view space looks down -Z
}

// --- spatio-temporal noise for GTAO / SSR (Hilbert 64x64 -> R2), see 3.1.4 ---
fn hilbert64(px: u32, py: u32) -> u32 {
    var x = px & 63u; var y = py & 63u; var idx = 0u;
    for (var lvl = 32u; lvl > 0u; lvl = lvl >> 1u) {
        let rx = select(0u, 1u, (x & lvl) > 0u);
        let ry = select(0u, 1u, (y & lvl) > 0u);
        idx += lvl * lvl * ((3u * rx) ^ ry);
        if (ry == 0u) { if (rx == 1u) { x = 63u - x; y = 63u - y; } let t = x; x = y; y = t; }
    }
    return idx;
}
fn spatio_temporal_noise(p: vec2u, frame: u32) -> vec2f {                           // frame = G.params.x; pass 0 when TAA is off
    let i = hilbert64(p.x, p.y) + 288u * (frame & 63u);
    return fract(vec2f(0.5) + f32(i) * vec2f(0.7548776662, 0.5698402910));
}

// --- probe volume lookup (3.3.4): faces packed along X with 1-texel replicated padding ---
// face index: 0:+X 1:-X 2:+Y 3:-Y 4:+Z 5:-Z ; dims = (Nx, Ny, Nz) in probes
fn probe_uvw(face: u32, g: vec3f, dims: vec3f) -> vec3f {
    let face_w = dims.x + 2.0;
    return vec3f((f32(face) * face_w + 1.0 + g.x) / (6.0 * face_w), g.y / dims.y, g.z / dims.z);
}
fn probe_ambient(vol: texture_3d<f32>, p: vec3f, n: vec3f, v: vec3f,
                 origin: vec3f, spacing: f32, dims: vec3f) -> vec4f {               // rgb = radiance-like E/pi, a = sky visibility
    let bias = (0.2 * n + 0.8 * v) * 0.75 * spacing * 0.3;                          // DDGI self-shadow bias [S7]
    let g = clamp((p + bias - origin) / spacing, vec3f(0.5), dims - vec3f(0.5));    // stay inside one face's texels
    let fx = select(0u, 1u, n.x < 0.0);
    let fy = 2u + select(0u, 1u, n.y < 0.0);
    let fz = 4u + select(0u, 1u, n.z < 0.0);
    let nn = n * n;                                                                  // weights sum to 1 for unit n
    return nn.x * textureSampleLevel(vol, lin_samp, probe_uvw(fx, g, dims), 0.0)
         + nn.y * textureSampleLevel(vol, lin_samp, probe_uvw(fy, g, dims), 0.0)
         + nn.z * textureSampleLevel(vol, lin_samp, probe_uvw(fz, g, dims), 0.0);
}

// --- GTAO multi-bounce (3.1.6): visibility A in [0,1], albedo rho per channel ---
fn multibounce(A: f32, rho: vec3f) -> vec3f {
    let a = 2.0404 * rho - vec3f(0.3324);
    let b = 4.7951 * rho - vec3f(0.6417);
    let c = 2.7552 * rho + vec3f(0.6903);
    return max(vec3f(A), ((A * a - b) * A + c) * A);                                 // never darker than plain AO
}

// --- Fibonacci sphere (bake-side, same maths in Rust) ---
fn fib_dir(i: u32, n: u32) -> vec3f {
    let z = 1.0 - (2.0 * f32(i) + 1.0) / f32(n);
    let r = sqrt(max(0.0, 1.0 - z * z));
    let phi = 2.3999632 * f32(i);                                                    // golden angle
    return vec3f(r * cos(phi), z, r * sin(phi));
}

// --- depth-aware 2x2 upsample of a half-res buffer (Low-tier GTAO, SSILVB) ---
fn bilateral_up(low: texture_2d<f32>, vz_low: texture_2d<f32>, p_full: vec2i, vz_full: f32) -> vec4f {
    let lc = (vec2f(p_full) + vec2f(0.5)) * 0.5 - vec2f(0.5);   // low-res continuous coordinate of this full-res pixel centre
    let base = vec2i(floor(lc));
    let f = lc - floor(lc);
    let dims = vec2i(textureDimensions(low));
    var acc = vec4f(0.0); var wsum = 0.0;
    for (var j = 0; j < 2; j++) { for (var i = 0; i < 2; i++) {
        let q = clamp(base + vec2i(i, j), vec2i(0), dims - vec2i(1));
        let wb = select(1.0 - f.x, f.x, i == 1) * select(1.0 - f.y, f.y, j == 1);   // bilinear weight
        let w = wb / (abs(textureLoad(vz_low, q, 0).x - vz_full) + 0.01 * vz_full); // depth similarity
        acc += w * textureLoad(low, q, 0); wsum += w;
    } }
    return acc / max(wsum, 1e-6);
}
```
Notes: `view_pos_from` multiplies the near-plane point by `z/near`; if `G.camera_pos.w` is not `near` in your build, read it from the Globals definition. `bilateral_up` is a first sketch (bilinear weights divided by a relative-depth distance, our judgement); test that a constant half-res image reproduces exactly and that a depth step does not bleed across. `multibounce` returns a vec3 so coloured sand brightens creases with warm colour; the `max` guard keeps it monotone.

### 3.9 Settings, tier parameters and debug views (proposal for the settings owner)

| field | Low | Medium | High | Ultra | meaning |
|---|---|---|---|---|---|
| `gtao_quality` | 1 half-res (or 0) | 1 | 2 | 3 | 0 off; 1 = XeGTAO Low (1,2); 2 = Medium (2,2) + bent; 3 = High (3,3) + bent |
| `gtao_radius_m` | 0.75 | 0.75 | 1.0 | 1.0 | EffectRadius |
| `gtao_denoise_passes` | 1 | 1 | 1 | 1 (2 when TAA is off) | |
| `gi_quality` | 0 | 0 (+baked sky vis) | 1 KPB | 2 KPB + SSILVB | 3.3.5 |
| `kpb_probe_spacing_outdoor_m` | - | - | 3.0 | 2.0 | outdoor grid |
| `kpb_probe_spacing_interior_m` | - | - | 1.0 | 0.75 | room grids |
| `kpb_entries_per_probe` | - | - | 48 | 64 | M |
| `kpb_rays_per_probe` | - | 128 (sky only) | 384 | 512 | bake only |
| `ssr_quality` | 0 | 0 | 1 | 2 | 0 off; 1 half-res Hi-Z, rough <= 0.35, 4 resolve, TAA temporal; 2 rough <= 0.6, 6 resolve, own temporal |
| `ssr_max_iterations` | - | - | 40 | 64 | Hi-Z loop bound |

Debug views to add (the README has 0 to 8): 9 bent normal (rgb), 10 raw AO vs denoised AO split, 11 GTAO edge bits, 12 probe-valid mask, 13 probe cube per face (+Y,-Y,+X), 14 bounce-only indirect, 15 SSR confidence, 16 SSR ray steps, 17 specular occlusion. Every one of them is a single `debug_view` switch in the forward/post shader.

Change log for implementers (what moves where): `gtao.rs`/`gtao.wgsl` (GTAO + denoise), new `ssr.rs`/`ssr.wgsl`, new `gi.rs`/`gi.wgsl` (P0 to P2) plus a CPU `gi_bake.rs` module (could live in `kiln_procgen` if it owns level geometry), `ambient.wgsl` (the hook; sky/ambient owner), `lighting_bindings.wgsl` + `layouts.rs` (foundation: new bindings, `ao_tex` format).

## 4. Decision table for bounce light

Ratings are for OUR case (static level known at load, fully dynamic sun/time of day, dynamic props that need not bounce, Arc 140V iGPU, 1920x1200, about 1.5 to 2 ms for GI + reflections). Costs marked (pub.) are published numbers on other hardware; (est.) are ours.

| option | quality for our look | runtime cost | memory | startup | dynamic sun | implementation effort | main risks |
|---|---|---|---|---|---|---|---|
| (a1) DDGI with RT hardware (wgpu ray query) [S7][S28] | high; multi-bounce, dynamic props contribute | UNKNOWN on Xe2: probe trace of 8k probes x 64 rays = 0.5M rays/frame + blends; NVIDIA reports 3.28 ms probe update + 0.70 shading on a 2080 Ti (pub., [S21] table, RTXGI) | probe textures about 10 to 30 MB | none | yes | high: experimental wgpu API, per-frame TLAS rebuild, leak handling, hysteresis tuning | experimental API may break; ray-query throughput on Arc 140V unmeasured; no refit; lag and noise |
| (a2) DDGI with software SDF tracing, startup-built SDF of the level [S21][S19] | high, no leaks by SDF visibility test | 1.67 ms at 1080p on RTX 2080 Ti (pub.: probe update 0.70, contact GI 0.41, shading 0.56); <5 ms on a GTX 970M at the lowest acceptable quality [S21]; our Arc 140V est. 4 to 8 ms: too slow | SDF volume 10s of MB + probes | SDF build a few s (CPU) | yes | high | cost; SDF resolution vs thin bunker walls (thin surfaces represented by one negative texel [S19]); dynamic props missing from SDF |
| (a3) KPB: static-transfer probes (our recommendation, a hybrid of (a) and (b)) [S12][S13][S14][S15][S32] | good for sun/sky bounce, sand-to-wall warmth, interior fill via doorways; no dynamic-prop bounce | est. 0.35 to 0.65 ms total | est. 50 to 60 MB (sparse transport) | est. 2 to 6 s CPU | yes (linear transport, any sun angle) | medium: CPU BVH + clustering + 3 compute passes + volume shading | leaks through thin walls (mitigated by room volumes), probe validity, ringing, bake time on large levels; stale if the level geometry ever changes (rebake) |
| (b) PRT sky-visibility SH per probe, no bounce | good for dark interiors/sky-facing walls; NO warm bounce | est. 0.1 to 0.2 ms (3 fetches + P0) | about 5 to 10 MB | under 1 s | yes (sky colour dynamic) | low to medium | the missing sand-bounce is the look we want: use only as the Low/Medium tier; this is KPB without surfel entries |
| (c) Reflective shadow maps from the sun cascade [S6][S21 intro] | one bounce from the sunlit receivers visible to the sun; no indirect occlusion (strong error indoors), sun only | 100s of gather samples per pixel at low res + upsample; cost not measured here ([S6]: costly, usable for a handful of lights) | RSM textures 2048^2 x 3 | none | sun only | medium | indirect shadows missing (light leaks into bunkers), noise/undersampling, cascade-dependent; original paper not read |
| (d) Radiance cascades [S10][S11][S9 NOT READ] | high detail in 2D; 3D versions heavy | 13.2 ms (RTX 3080 Laptop, 1 spp raytracing 6.1 ms, pub. [S10]); 30 to 50 ms on RTX 3060 for the original 3D SPWI [S11]; 32 to 156 ms at 1080p on an M1 (pub. [S11]) | 100s of MB | none | yes | very high | far beyond the budget; interesting for 2D side-scrolling, not here |
| (e) Analytic ground bounce (sun-driven ground colour x (1-n.y)/2 x AO) | roughly 70 to 80% of the sand-bounce look on outdoor walls; wrong in shadow and interiors | about 0.02 ms | 0 | 0 | yes | trivial | bounce persists inside shadows; interiors need sky visibility; no coloured bounce from walls |
| (f) SSILVB screen-space indirect [S6] | near-field colour bleed, thin-object aware | est. +0.8 to 1.2 ms at half res (RTX 2080: GTAO-like sampling +0.01 to 0.02 ms, plus colour fetches) | 2 to 10 MB | 0 | yes | medium | off-screen sources vanish; double counting with probes; previous-frame colour lag |
| (g) Lumen-class software tracing [S20] | best of the dynamic options | 2.8 to 4.3 ms on PS5 at 1080p (High, 1/16 rays/pixel, pub.) | large | none | yes | enormous | out of budget by a wide margin |
| (h) voxel cone tracing / LPV | medium; leaks | VXGI diffuse 5.24 ms on RTX 2080 Ti (pub., [S21] table) | large | none | yes | high | Remedy tried VCT and VPL and found the cost too high for the quality [S14] |

Recommendation:
- High: (a3) KPB with (b)'s sky term built in. Ultra: (a3) + (f) SSILVB (+ optional 3.7 R1/R2 once measured). Low: (e) with the baked sky-visibility scalar (the sky-only half of (b)) if even that is affordable, else (e) alone. Medium: (b) + (e).
- Reasoning in one sentence: every dynamic option costs more than our whole GI budget on this GPU, and every cost in a static level that can be moved to load time (visibility) should be, which leaves only linear algebra at runtime [S13][S15].

## 5. Gaps (what could not be found or verified)

1. No measured numbers for ANY of these passes on Arc 140V (Xe2). All ms values are scaled estimates from published numbers on an i7-1195G7 iGPU (XeGTAO), PS4, RTX 2080/2080 Ti and similar. First action for the implementers: add per-pass timers and replace the estimates in this file.
2. Ray-query cost on Xe2 is unknown. No Intel document covers Xe2 RT throughput; the Intel RT guide covers Xe-HPG (Arc A-series) only [S30]. The wgpu feature is experimental; Mesa ANV exposes the Vulkan extensions here [L1] but whether wgpu 31's ray-query path performs well on it has not been tested. Plan in 3.7.
3. XeGTAO internals not fully verified: `DenoiseBlurBeta` default (recalled about 1.2), the exact mul/add of the depth-prefilter weights, and the precise screen-radius clamp. The Low/Medium slice-step mapping came from the kernel entry points [S4] and contradicts the README wording [S1]; the code mapping is used. `XE_GTAO` constants themselves ([S3]) were read.
4. The exact spherical-cap intersection formula of GTSO (appendix C of [S5]) was not read in full; brief 3.6 gives a labelled approximation and a plan to bake the 4D table at load.
5. SSILVB bitmask rounding/centering detail: the pseudocode text extraction was garbled; the formula in 3.2.1 is our reading of Algorithm 1 and must be checked against a test (sector counts for known angle spans). The angles are measured relative to the projected normal; the Unity/GTAO reference port by the authors was not read.
6. Hi-Z traversal: Uludag's GPU Pro 5 chapter (the standard reference) is paywalled and its code was never released; the algorithm in 3.5.4 is reconstructed from [S22], [S24] descriptions and our derivation (affine depth in screen space). The AMD SSSR performance table was in an unread tail of the page.
7. Stachowiak's original SIGGRAPH slides were read through a fetch-tool extraction of the SlideShare copy, not the PDF; per-stage timings were not mapped reliably (only totals are quoted).
8. Reflective shadow maps: the original paper and the Intel layered-RSM paper could not be fetched; RSM is evaluated only from how [S6] and [S21] describe it. Radiance Cascades' original paper: also not read (404); the 3D follow-ups [S10][S11] were used.
9. The sun path: KPB bakes sun visibility per time slot along `sun_dir_at(time_of_day)`; if the game later allows arbitrary sun directions (season/latitude), the slot table must be rebaked (about 1 s) or switched to a spherical bin set; not specified by the README.
10. Foundation questions to resolve: (i) can the prepass write a shading normal + final roughness for glossy materials (3.5.7); (ii) the exact meaning of `roughness` in `normal_rough.w` and `Surface.roughness` (perceptual or alpha); (iii) how `ground_ambient` is currently set by `sky.rs` (3.3.7); (iv) whether `kiln_physics` has a static BVH usable for the bake; (v) whether the level exposes per-material mean albedo and room AABBs.
11. Not covered by any source read: capsule/contact shadows for dynamic props, lamp-bounce (3.3.6) leak behaviour, reflection captures at load (render-the-level cubemaps), and screen-space contact shadows (README `contact_shadows`, a different effect).
12. Probe-volume leak handling beyond room volumes (per-probe connectivity bits) is described from CoD:IW's idea [S32]; the 24-fetch manual path was not designed in detail.
13. Colour handling: README states radiance units but not the magnitude of `sun_illum` (f16 range of the probe texture should be checked; 3.3.8).
