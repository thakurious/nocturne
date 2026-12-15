# Lighting, shadows and PBR: external references

Area: real-time direct lighting for Kestrel Range (kiln_render): cascaded shadow maps, shadow filtering, contact shadows,
clustered forward shading, physically based shading correctness, sky-driven ambient specular.
Written 2026-12-14. Tags: `[S#]` = claim taken from source S#. `(our judgement)` = our own reasoning/arithmetic, not from a source.
`(derived)` = we derived it and checked it numerically with a throwaway script, still unverified on the GPU.
Assumed camera for all numeric examples: vertical FOV 70 degrees, aspect 16:10, render 1920x1200 (our judgement; change if the game differs).

---------------------------------------------------------------------------------------------------------------------------------

## 1. Source index

Depth: 1 = skim-level / thin, 5 = definitive, implementable.
Status honesty: "READ fully" = I read the whole technical text; "READ partly" = I read the named sections only;
"READ via summary" = the page was read by the WebFetch helper model, not by me line by line.

| id | title | author / org | year | URL | type | depth | status | what it gives us |
|---|---|---|---|---|---|---|---|---|
| S1 | A Sampling of Shadow Techniques | Matt Pettineo (MJP) | 2013 (upd. 2016) | https://mynameismjp.wordpress.com/2013/09/10/shadow-maps/ (static mirror https://therealmjp.github.io/posts/shadow-maps) | blog + sample | 4 | READ fully (article, not the code repo) | Stable cascades (sphere fit + snapping), SDSM discussion, PSSM lambda, filter options and their measured costs, bias recipes and starting values, EVSM/MSM costs |
| S2 | Cascaded Shadow Maps | Microsoft (DirectX SDK article) | 2010 | https://learn.microsoft.com/en-us/windows/win32/dxtecharts/cascaded-shadow-maps | docs | 3 | READ partly (partitioning, fit to scene/cascade, selection, blending, PCF, bias, ddx/ddy receiver plane; skipped VSM and D3D mapping) | Interval vs map based selection, blend band, receiver-plane bias idea, why bias grows with kernel size |
| S3 | Common Techniques to Improve Shadow Depth Maps | Microsoft | 2010 | https://learn.microsoft.com/en-us/windows/win32/dxtecharts/common-techniques-to-improve-shadow-depth-maps | docs | 3 | READ partly (artefact taxonomy, slope-scale bias, tight projection; skipped light-movement snapping text) | Names and causes of perspective/projective aliasing, acne, Peter Panning; tight near/far |
| S4 | Shadow Mapping Summary, Part 1 | Ignacio Castano (The Witness) | 2013 | https://the-witness.net/news/2013/09/shadow-mapping-summary-part-1/ | blog | 5 | READ fully | Bilinear-tap optimised PCF derivation and the 5x5 closed form; acne strategy; sin/tan bias scaling; cascade-to-cascade bias interpolation |
| S5 | Parallel-Split Shadow Maps on Programmable GPUs (GPU Gems 3 ch. 10) | Zhang, Zhu, Hu, Sun (NVIDIA book) | 2007 | https://developer.nvidia.com/gpugems/GPUGems3/gpugems3_ch10.html | book chapter | 3 | READ partly (text extracted; the split-formula images were not extractable) | Practical split scheme concept (log + uniform blend), crop-matrix fit, scene-dependent near/far bounding of casters/receivers |
| S6 | Sample Distribution Shadow Maps (SIGGRAPH 2010 Advances) | Andrew Lauritzen (Intel) | 2010 | https://www.advances.realtimerendering.com/s2010/Lauritzen-SDSM(SIGGRAPH%202010%20Advanced%20RealTime%20Rendering%20Course).pdf | slides + notes | 4 | READ fully (speaker notes text) | Why tight near plane matters most, log partitions, tight light-space bounds, ~1 ms reduce cost at 1080p on 2010 GPUs, culling benefit |
| S7 | Screen Space Shadows (Advances 2023) + "Inside Bend: Screen Space Shadows" | Graham Aldridge, Bend Studio (Sony) | 2023 | https://www.bendstudio.com/assets/cms/downloads/screen_space_shadows.zip ; https://bendstudio.com/blog/inside-bend-screen-space-shadows | slides + blog | 4 | READ fully (slide text and notes from the pptx; images not viewed). Public code zip NOT downloaded/read | Ray in screen space is straight; depth interpolates linearly; aliasing + under-sampling failure modes; edge-aware bilinear; 1D wavefront trick; 60 samples = 0.19 ms on PS5 at 1440p; disocclusion limits |
| S8 | Physically Based Rendering in Filament | Romain Guy, Mathias Agopian (Google) | living doc | https://google.github.io/filament/Filament.md.html | engine docs | 5 | READ partly (BRDF summary, energy comp, light units, punctual lights, falloff, IBL, occlusion, exposure/EV, pre-exposed lights, clustered forward, color temperature) | The most implementable single reference for sections 3.4 to 3.6 |
| S9 | Filament Materials Guide | Google | living doc | https://google.github.io/filament/Materials.md.html | engine docs | 2 | READ via summary (first 100k chars) | specularAntiAliasing defaults (variance 0.15, threshold 0.2), AO/specular AO modes |
| S10 | Real Shading in Unreal Engine 4 (course notes) | Brian Karis (Epic) | 2013 | https://blog.selfshadow.com/publications/s2013-shading-course/karis/s2013_pbs_epic_notes_v2.pdf | course notes | 5 | READ partly (BRDF choices, split-sum, light falloff, area lights incl. sphere/tube) | Windowed inverse-square falloff; why D-widening fails for GGX; representative point + normalisation; tube light formulas |
| S11 | Moving Frostbite to Physically Based Rendering v3 | Sebastien Lagarde, Charles de Rousiers (EA) | 2014 | https://seblagarde.files.wordpress.com/2015/07/course_notes_moving_frostbite_to_pbr_v32.pdf | course notes | 5 | READ partly (units/EV, punctual lights and falloff, sun, sphere/disk emitter conversion, dominant direction, specular occlusion; skipped most area-light integration and SSR) | Real measured lamp data, sun/sky lux table, spot-light power convention, luminance of emitters, specular occlusion function |
| S12 | Clustered Deferred and Forward Shading | Olsson, Billeter, Assarsson (HPG) | 2012 | https://www.cse.chalmers.se/~uffe/clustered_shading_preprint.pdf | paper | 4 | READ partly (cluster subdivision formula, cluster-key concept, overview; two-column extraction was garbled so I did not rely on results tables) | Near-cubical cluster depth formula; why clustering beats tiling for depth discontinuities |
| S13 | Practical Clustered Shading | Emil Persson (Avalanche) | 2013 | https://www.humus.name/Articles/PracticalClusteredShading.pdf | slides | 4 | NOT READ: host returned a bot-check page ("Security Check") to curl and WebFetch | (none; do not rely) |
| S14 | The Devil is in the Details: idTech 666 | Tiago Sousa, Jean Geffroy (id) | 2016 | https://advances.realtimerendering.com/s2016/Siggraph2016_idTech6.pdf | slides | 2 | READ partly (slides are mostly image-only; text gave the slice formula and the CPU voxelisation pseudo-code) | ZSlice = Near*(Far/Near)^(slice/numSlices); per-slice CPU job registering items into cells; light loop shape |
| S15 | DOOM (2016) graphics study | Adrian Courreges | 2016 | https://www.adriancourreges.com/blog/2016/09/09/doom-2016-graphics-study/ | long-form write-up | 3 | READ via summary (WebFetch helper) | 16x8x24 = 3072 clusters, up to 256 lights/decals/probes per cluster, CPU voxelisation, depth-EQUAL forward pass, shadow atlas 8k x 8k with cached static maps |
| S16 | A Primer On Efficient Rendering Algorithms and Clustered Shading | Angel Ortiz | 2018 | http://www.aortiz.me/2018/12/21/CG.html | blog | 3 | READ partly (slice formula with scale/bias, 16x9x24 choice, AABB per cluster, compute binning with shared-memory light batches) | Concrete GPU binning layout (offset+count grid, global index list, atomic counter) |
| S17 | A Multiple-Scattering Microfacet Model for Real-Time Image-Based Lighting | Carmelo Fdez-Aguera | 2019 | https://jcgt.org/published/0008/01/03/ | paper (JCGT) | 5 | READ partly (derivation summary + both GLSL listings) | Exact IBL multiscatter formulas for metals and dielectrics from the existing split-sum LUT |
| S18 | Revisiting Physically Based Shading at Imageworks | Christopher Kulla, Alejandro Conty | 2017 | https://blog.selfshadow.com/publications/s2017-shading-course/imageworks/s2017_pbs_imageworks_slides_v2.pdf | slides | 4 | READ partly (slide text skim; relied on S8 for the real-time form) | Multiscatter lobe definition, 32x32 E table / E_avg table sizes |
| S19 | Filtering Distributions of Normals for Shading Antialiasing | Kaplanyan, Hill, Patney, Lefohn | 2016 | https://research.nvidia.com/sites/default/files/pubs/2016-06_Filtering-Distributions-of/NDFFiltering.pdf | paper (HPG) | 3 | READ partly (text grep: clamping, deferred storage, normal-map combination; not the full derivation) | The original specular AA idea; limits of derivative estimation |
| S20 | Stable Geometric Specular Antialiasing with Projected-Space NDF Filtering | Yusuke Tokuyoshi, Anton Kaplanyan | 2021 | https://jcgt.org/published/0010/02/02/paper.pdf | paper (JCGT) | 5 | READ partly (abstract, listings 1-5, constants, overhead) | Production-ready ALU-only specular AA with constants; supersedes the 2019 I3D paper "Improved Geometric Specular Antialiasing" (NOT READ) |
| S21 | Fast Filtering of Reflection Probes | Josiah Manson, Peter-Pike Sloan (Activision) | 2016 | https://www.activision.com/cdn/research/paper_egsr.pdf | paper (EGSR) | 3 | READ partly (intro, filtered-importance-sampling mip formula, timings) | Mip selection for importance-sampled cubemap prefilter; cost numbers |
| S22 | Next Generation Post Processing in Call of Duty: Advanced Warfare | Jorge Jimenez (Activision) | 2014 | https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare/ | slides (blog post read) | 3 | Blog description READ; the 427 MB pptx was NOT downloaded | Statement that CoD:AW shadows use an 8-tap filter with interleaved gradient noise plus a spiral pattern for temporal stability |
| S23 | Interleaved Gradient Noise: A Different Kind of Low Discrepancy Sequence | Alan Wolfe (demofox) | 2022 | https://blog.demofox.org/2022/01/01/interleaved-gradient-noise-a-different-kind-of-low-discrepancy-sequence/ | blog | 3 | READ via summary | IGN constants and the per-frame scroll offset |
| S24 | Intel Arc A-series Graphics Gaming API Developer and Optimization Guide | Intel | 2022 | https://www.intel.com/content/www/us/en/developer/articles/guide/arc-a-series-gaming-api-developer-optimization.html | vendor guide | 3 | READ via summary. NOTE: Xe-HPG (Alchemist), not Xe2. Directionally relevant only | Thread-group size, branching, FP16 rate, sample_d cost, depth-format advice |
| S25 | Practical Real-Time Strategies for Accurate Indirect Occlusion (GTAO/GTSO) | Jimenez, Wu, Pesce, Jarabo | 2016 | https://www.activision.com/cdn/research/Practical_Real_Time_Strategies_for_Accurate_Indirect_Occlusion_NEW%20VERSION_COLOR.pdf | tech report | 4 | NOT READ (downloaded; only search-snippet level knowledge). Belongs mainly to the GTAO owner | Pointer for bent-normal specular occlusion (GTSO) |
| S26 | Percentage-Closer Soft Shadows | Randima Fernando (NVIDIA) | 2005 | https://developer.download.nvidia.com/shaderlibrary/docs/shadow_PCSS.pdf | whitepaper | 3 | NOT READ (search snippets only: blocker search, penumbra width formula) | Concept only |
| S27 | Efficient Virtual Shadow Maps for Many Lights | Olsson, Sintorn, Kampe, Billeter, Assarsson | 2014 | https://www.cse.chalmers.se/~uffe/ClusteredWithShadows.pdf | paper | 3 | NOT READ (downloaded, abstract only) | Pointer for many shadowed local lights (we need only a few) |
| S28 | A Scalable and Production Ready Sky and Atmosphere Rendering Technique | Sebastien Hillaire (Epic) | 2020 | https://blog.selfshadow.com/publications/s2020-shading-course/hillaire/s2020_pbs_hillaire_slides.pdf | slides | 2 | READ partly (skimmed; contains nothing on cubemap capture for ambient). Atmosphere belongs to the sky owner | Sky-view LUT cost context only |
| S29 | Efficient Real-Time Shadows (SIGGRAPH 2012 course notes) incl. Valient's "Practical considerations" | Eisemann, Assarsson, Schwarz, Valient, Wimmer | 2012 | https://www.cse.chalmers.se/~uffe/SIGGRAPH2012CourseNotes.pdf | course notes | 2 | READ partly (section 7 only): joint-bilateral upsampling of screen-space shadows, spatial sample distribution | Justifies a half-res bilateral-upsampled shadow mask as a scale-down lever |
| S30 | Lux (illuminance table) | Wikipedia | live | https://en.wikipedia.org/wiki/Lux | reference | 2 | READ via summary | Sunrise/sunset 400 lx, full moon 0.05-0.3 lx, starlight 1e-4 lx, etc. |
| S31 | Sodium-vapor lamp | Wikipedia | live | https://en.wikipedia.org/wiki/Sodium-vapor_lamp | reference | 2 | READ via summary | HPS about 100 lm/W; white HPS about 2500 K; LPS 589.3 nm monochromatic |
| S32 | wgpu 31.0.1 Features docs; WGSL spec | gfx-rs; W3C | 2026 | https://docs.rs/wgpu/latest/wgpu/struct.Features.html ; https://www.w3.org/TR/WGSL/ | API docs | 3 | READ partly: wgpu feature list read; WGSL spec section on built-in texture functions NOT reached (content truncated by fetch). Only the derivative-uniformity rule list was confirmed | DEPTH_CLIP_CONTROL exists; textureSampleCompare is in the uniformity-checked list, textureSampleCompareLevel is not |
| S33 | Stable Cascaded Shadow Maps (ShaderX6) | Michal Valient | 2008 | book chapter | 4 | NOT READ (paywalled book). Described second-hand in S1 | (use S1's description) |
| S34 | Cascaded Shadow Maps whitepaper | Rouslan Dimitrov (NVIDIA) | 2007 | https://developer.download.nvidia.com/SDK/10/opengl/src/cascaded_shadow_maps/doc/cascaded_shadow_maps.pdf | whitepaper | 3 | NOT READ (located only) | none |
| S35 | Shadow Mapping Summary, Part 2 (cascade placement + render optimisations) | Ignacio Castano | 2013 | not located (guessed the-witness.net URL returned only a blog shell; the ludicon.com mirror returned HTTP 500) | blog | 4 | NOT READ / not located | none |

Not found at all: Killzone-specific shadow talks beyond S29; a published Intel Xe2 / Lunar Lake developer optimisation guide (see Gaps).

---------------------------------------------------------------------------------------------------------------------------------

## 2. Recommended design for Kestrel Range

One page. Reasoning first, numbers after. Everything here is checked against ARCHITECTURE.md sections 5.5 and 6 and kiln_render/README.md.

**Core finding that shapes everything**: at golden hour the sun elevation is roughly 5 to 10 degrees, so sunlit flat ground has N.L = sin(elevation) of about 0.09 to 0.17 (our arithmetic).
All ground and roofs are near-grazing receivers. That is the worst case for shadow acne, projective aliasing and Peter Panning, and the case where
a fixed small PCF kernel looks hard and "cardboard". The sun's angular diameter is about 0.53 degrees [S11 footnote 28: 0.526 to 0.545], so the
physical penumbra width is about 0.0093 x (receiver-to-blocker distance) (derived: 2 tan(0.265 deg)). A tower shadow cast 20 m onto the ground should have a penumbra of about 19 cm;
a 5 x 5 texel PCF at 1.5 cm texels gives about 4 cm. Contact-hardening softness is therefore a fidelity requirement here, not an extra.

**Sun shadows (shadows.rs, shadow_sampling.wgsl)**
1. 4 cascades on High/Ultra, 3 on Medium, 2 on Low, practical split scheme with lambda about 0.8 and a clamped split near of 0.3 m [S1, S5 concept; constants our judgement]. For D = 200 m the splits come out at roughly 11, 26, 61, 200 m (derived).
2. Stable fit: bounding sphere of each frustum slice, ortho projection of diameter 2R, light-space centre snapped to texel increments [S1 describing S33]. Expected texel sizes at 2048 (derived): 1.5, 3.4, 8, 26 cm for the four cascades.
3. Depth array `texture_depth_2d_array`, one layer per cascade, `Depth32Float` on High/Ultra, `Depth16Unorm` on Low/Medium (our judgement: ortho depth is linear so D16 is adequate with normal-offset; verify on a grazing ground screenshot).
4. Bias = normal offset scaled by texel x sin(theta) + analytic receiver-plane depth slope per tap + small constant; slope term clamped; bias magnitude interpolated across the cascade blend band [S4 for sin/tan scaling and interpolation; analytic plane is our judgement, using the geometric normal].
5. Caster culling per cascade by a cylinder test (2D circle in light XY, unbounded toward the sun) so tall mesa/towers outside the frustum still cast; tight near plane from the actual caster set [S5, S6, S3].
6. Update amortisation: cascades 0 and 1 every frame, cascade 2 every 2nd frame, cascade 3 on a 4-frame cadence or when the camera leaves a guard band (our judgement; the caching idea is in S15 for local lights).

**Filtering**
- Cascades 2 and 3 (beyond about 25 m): Castano optimised PCF, 5x5 kernel = 9 hardware compare taps, with a world-space radius [S4, S1 for world-space-constant kernels].
- Cascades 0 and 1 (High/Ultra only): PCSS-lite, a 6-tap blocker search then a 12 to 16 tap Vogel-disk filter, rotated per pixel with interleaved gradient noise animated per frame, resolved by the existing TAA [S22, S23 for the IGN approach; PCSS concept S26 NOT READ; sizes our judgement]. Penumbra width from the sun's angular size, not a user light-size slider.
- VSM/EVSM/MSM rejected: EVSM4 2048 with MSAA+mips cost about 11.5 ms over a 7x7 PCF on the author's desktop GPU, and even the "reasonable" 1024+4xMSAA setting was about 3 ms slower [S1]; 4x32-bit-float texels per sample is a bandwidth hit on a shared-memory iGPU, and the light-bleeding tuning is scene dependent [S1].

**Contact shadows** (High: 16 steps, Ultra: 24 to 32 steps): a compute/fragment ray march in the prepass depth toward the sun, thickness-tested, jittered with IGN, TAA-resolved; skip viewmodel pixels (depth >= 0.9) [S7 design; sizes our judgement]. Not a replacement for the cascades; it covers sub-texel detail and the far cascade.

**Clustered local lights**: CPU froxels, 64 px tiles x 24 exponential slices (30 x 19 x 24 = 13,680 clusters at 1920x1200), cap 32 lights per cluster, u8 light indices packed 4 per u32, offset+count packed in one u32 [S8 CPU assignment and 16-light cap; S15 16x8x24 and CPU voxelisation; S16 24 slices; layout our judgement]. With 56 lights the CPU cost is negligible; the win is fragment work: the 10 ms brute-force forward pass should drop toward the 4.5 ms budget because each pixel evaluates about 2 to 8 lights instead of 56 (expectation, our judgement; measure).
Up to 4 spot lights get shadow maps in one 2048 x 2048 D16 atlas (4 tiles of 1024), cached for static casters (S15 idea). Point lights are unshadowed; mitigate leaking with zone tags (our judgement).

**PBR**: keep the existing GGX + height-correlated Smith + Schlick core [S8]. Move to physical units with pre-exposure (Section 3.5) because Rgba16Float overflows at 65,504 and a 50,000 lx sun already generates specular highlights beyond that. Add the Kulla/Conty energy compensation for direct and Fdez-Aguera for IBL [S8, S17]. Add isotropic projected-space specular AA (3 derivatives, about 0.1 ms in the authors' measurement, S20). Area lights: sphere representative point with the energy normalisation for lamp heads, tube for strip lights [S10].

**Ambient specular from the procedural sky**: a 64x64-per-face HDR sky cubemap rendered from the sky model with the sun disc excluded, GGX-prefiltered into mips with filtered importance sampling (32 samples + mip selection, [S21 formula]), diffuse as 9-coefficient SH from a low mip, updated 1 face per frame or on time-of-day change; sampled with the split-sum LUT already in `Surface.dfg`; occluded by AO, Lagarde specular occlusion and horizon term [S8, S11].

**Expected GPU cost (our judgement, to be replaced by measurement)**: shadow depth passes 0.9 to 1.4 ms at High (2.75 cascades/frame average, culled, LOD-biased); sun shadow sampling 0.6 to 1.0 ms at 1920x1200; contact shadows 0.3 to 0.5 ms; cluster upload negligible; forward pass saving 3 to 5 ms from clustering. Total shadows stay near the 2.0 ms budget only if cascade 3 is amortised and PCSS-lite is limited to the two near cascades.

---------------------------------------------------------------------------------------------------------------------------------

## 3. Implementation briefs

Conventions used below: reverse-Z everywhere; "toward the sun" vector `L = G.sun_dir.xyz`; world metres; wgpu NDC z in [0,1].

### 3.1 Cascaded shadow maps for a low sun over a 200 m scene

**3.1.1 Why 4 cascades, and what to expect (derived numbers)**
- Practical split scheme: split_i = lambda * n * (D/n)^(i/N) + (1 - lambda) * (n + (D - n) * i/N). The text of S5 and S6 describes exactly this log/uniform blend with a tunable parameter, and S1 exposes it as "PSSM Lambda"; the exact equation image in S5 could not be extracted, so the form above is the standard one (our reading, consistent with S1/S5/S6 prose). S6: logarithmic is theoretically optimal but "it is very important to have tight bounds on the near plane in particular, or else the majority of partitions and resolution will be wasted in empty space near the camera".
- Constants (our judgement): n = 0.3 m (do not use the 0.05 m camera near for splits), lambda = 0.8, D = preset distance.
  For D = 200 m, N = 4: splits 11.2, 26.2, 61.4, 200 m (derived).
- Bounding-sphere radius per slice (derived, wide 16:10 frustum, 70 degree vertical FOV): 14.8, 34.6, 81, 264 m. Texel size at 2048: 1.45, 3.4, 7.9, 25.8 cm.
  Pixel footprint at the far end of each slice (0.00117 x z): 1.3, 3.1, 7.2, 23.4 cm. So texel-to-pixel ratio is about 1.1 at each cascade's far end and 2.6 to 3.6 at its near end (the ratio is b/a for a slice [a,b]).
  Consequence: the far cascade is visibly coarse at 60 to 100 m; fix with a larger map for the last cascade (3072/4096), more cascades, or accept it (it is the sun's far shadow; the contact-shadow pass and the 25 cm texels hide behind the 0.0093 x d physical penumbra at that range). Add a debug view "texel:pixel ratio" and set the acceptance gate at <= 3.
- Sphere fit formula for slice [a,b] (view-space depths along the camera axis), `k = tan(fov_y/2) * sqrt(1 + aspect^2)`:
  if `k*k >= (b-a)/(b+a)` then centre depth = b, radius = b*k; else centre depth = 0.5*(a+b)*(1+k*k), radius = 0.5*sqrt((b-a)^2 + 2*(b*b+a*a)*k*k + (b+a)^2*k^4) (derived; verify in a unit test that all 8 slice corners lie inside the sphere). For our wide FOV the first case always applies, so every sphere is centred on the slice's far-plane centre.
  Round R up to the next 1/16 m and keep it constant while FOV and splits are unchanged; S1 notes stability "provided that your cascade partitions never change (which means that changing your FOV or near/far clip planes can cause issues)". Re-fit and accept a one-frame shimmer on FOV zoom.
- Alternatives considered: SDSM (fit to actual min/max depth) gives better resolution but needs a GPU reduction and CPU readback or a fully GPU-driven path; S6 measured about 1 ms overhead at 1080p on 2010 GPUs; S1 shows readback latency hazards. Rejected for now (our judgement); a CPU-side conservative near bound from terrain/scene bounds is the cheap version of "tight near plane".

**3.1.2 Per-frame mechanism**
1. Inputs from `RenderFrame`: unjittered camera (position, basis, fov, aspect), `Environment.sun_dir`, settings.shadows {size, cascades, distance}.
2. Compute splits (above) and per-cascade sphere (centre `c_i` in world, radius `R_i`).
3. Light basis: `z_l = L` (toward sun, so light travels along -L), pick `x_l = normalize(cross(world_up, L))`, `y_l = cross(L, x_l)`; if |L.y| > 0.999 use another up. Light-space coordinates of a point p: `(dot(p,x_l), dot(p,y_l), dot(p,L))`.
4. Texel snapping: `w_i = 2 R_i / size`. Take the sphere centre in light space, `cx = floor(cx / w_i) * w_i`, `cy = floor(cy / w_i) * w_i` (same for y). Z is not snapped. [S1 describing S33: "projections are snapped to texel-sized increments so that you don't get sub-texel sample movement".] The ortho window is `[cx - R, cx + R] x [cy - R, cy + R]`.
5. Depth range (the part that matters at low sun):
   - far_z (away from the light) = `centre_z - R` (receivers can't be farther).
   - near_z (toward the sun) = max over casters that pass the cylinder test (3.1.4) of `max_z(caster AABB)`, clamped to `centre_z + R + max_caster_reach` where max_caster_reach is a cap (start 600 m; our judgement). S5 does the same with caster/receiver AABBs: "near plane ... bound either V_i or any shadow caster". S3: tight near/far reduces acne and Peter Panning.
   - Because the shadow projection is orthographic, depth is linear and enlarging the range only costs resolution: a 700 m range in D32 float is about 0.1 mm per step, in D16Unorm about 1 cm per step (derived). Reverse-Z gives nothing special for an ortho projection (our judgement); keep it only so the comparison convention is uniform.
   - Optional safety: if the adapter supports `Features::DEPTH_CLIP_CONTROL` (listed for desktops in S32) set `unclipped_depth: true` on the shadow pipeline so a caster beyond near_z is clamped instead of clipped; do not depend on it.
6. Projection matrix (column-major, WGSL-friendly) for window `[l,r] x [b,t]` and depth range `[nz,fz]` in reverse mapping (depth 1 at near_z, 0 at far_z): `ndc.x = 2(x-l)/(r-l) - 1`, `ndc.y = 2(y-b)/(t-b) - 1`, `ndc.z = (fz_coord - z)/(fz_coord - nz_coord)` evaluated with z along `L`. Store `view_proj[i]` in the existing `ShadowData` uniform. Add per-cascade `texel_world[i]` (= w_i) and `depth_range[i]` (= near_z - far_z in metres) alongside the existing params (x cascades, y texel, z bias, w normal bias); additive fields go at the end of the struct per README rule.
7. Render pass i into layer i: `RenderPassDepthStencilAttachment` with a view of array layer i (`TextureViewDimension::D2`, base_array_layer i), `depth_load_op = Clear(0.0)` (reverse-Z clear), pipeline depth compare `Greater`, depth write on, no fragment stage (depth only), back-face culling (front faces are rendered). Rationale for not rendering back faces: S4 says it is "more prone to light leaking and does not really solve the acne problems on thin walls".
   Wind-swayed instances must run the same vertex sway in the shadow vertex shader or their shadows detach.

**3.1.3 Sampling side (WGSL notes)**
- Bindings already frozen: `shadow_map: texture_depth_2d_array`, `shadow_samp: sampler_comparison` with `GreaterEqual` (reverse-Z) [README].
- Comparison semantics: for `sampler_comparison` the result is 1.0 when `compare(depth_ref, stored)` passes. With reverse-Z "lit" means the receiver is at least as close to the light as the stored occluder, i.e. `depth_ref >= stored`, so `GreaterEqual` is right, and a bias that moves the receiver toward the light is an ADD in reverse-Z (it would be a subtract in conventional Z). Verify with a test on a flat plane: wrong sign gives full acne or no shadows (our judgement; the sign convention follows from the reversed mapping).
- Use `textureSampleCompareLevel(shadow_map, shadow_samp, uv, layer, depth_ref)` rather than `textureSampleCompare`: the latter is subject to the derivative-uniformity rule (S32 listing: textureSample, textureSampleBias, textureSampleCompare are checked; textureSampleCompareLevel is not), and the cascade-selection and blend branches are non-uniform. Exact signature (array_index as i32/u32) I could not re-confirm from the truncated spec fetch; check naga's validation test.
- Linear filtering on a comparison sampler gives hardware 2x2 PCF per tap [S2 describes the hardware behaviour: "returns a percentage of the pixels that passed the depth test"]. Create the sampler with `mag_filter: Linear, min_filter: Linear, compare: Some(GreaterEqual)`, clamp-to-edge.
- Cascade selection: interval-based on view depth; S2: "slightly faster than map-based", map-based uses space better when cascades do not align. With sphere fits that overlap generously, interval-based is right. `view_depth = -(G.view * vec4(world_pos,1)).z` (hook receives `view_depth` already).
- Blend band: blend over the last 10% of each cascade's depth interval (width our judgement) with a dynamic branch so most pixels sample once [S2: "The shader performs a dynamic branch so that the vast majority of pixels only read from the current cascade"]. Keep the filter radius constant in WORLD units across cascades, which hides most of the seam and lets you skip blending at Low [S1].
- Position lookup: `p_biased = world_pos + n_geo * normal_offset`, then `ls = M_i * vec4(p_biased, 1)`, `uv = ls.xy * vec2(0.5, -0.5) + 0.5` (wgpu texture v points down; sign depends on how you built the ortho matrix, check with the debug view), `depth_ref = ls.z + slope_bias + const_bias`.

**3.1.4 Caster culling per cascade (CPU, culling.rs)**
- Cylinder test: instance bounding sphere centre `p`, radius `r`: light-space XY distance to cascade centre `d_xy = length((dot(p-c,x_l), dot(p-c,y_l)))`; keep if `d_xy <= R_i + r` AND `dot(p - c, L) >= -(R_i + r)` (not behind the receiver region). No upper z bound (anything toward the sun can cast), apart from the reach cap. This is a 2D test because the ortho volume is a box in light space: the sphere is a safe upper bound of the box in XY, use the box if you want exactness (our judgement).
- Small-caster cull: skip instances whose bounding radius is below about 1.5 texels of that cascade in cascades 2 and 3, and also skip instances with `CAST_SHADOW` unset (our judgement; S3 notes that too-small effective resolution makes thin objects such as wires fail anyway).
- LOD: pass a smaller `CullView::lod_bias` (already in the architecture). Casters 4+ cascade texels wide at LOD1 or LOD2 are fine; silhouettes dominate shadow shape (our judgement).
- Early-out stats: expose `shadow_casters_drawn[cascade]` in `FrameStats`; goal is far cascade < 25% of the main view's triangle count (1.9 M tris today), else raise the small-caster cull.
- SDSM remark: tight light-space bounds also act as "free occlusion culling" for the shadow pass [S6]. Our CPU cylinder test is the simple analogue.

**3.1.5 Depth bias strategy (low sun, reverse-Z)**
Four components, all scaled by the cascade texel size `w` (metres) so they are consistent across cascades [S1: "I scale it based on the depth range of the cascade in order to make it consistent across cascade boundaries"; S4: "magnitude of the offsets is proportional to the size of the texels and the filtering radius"]:
1. Normal offset: `p += n_geo * w * k_n * sin(theta)` with `sin(theta) = sqrt(1 - NoL*NoL)`, NoL from the GEOMETRIC normal (pass `ng`). S1's recipe: small manual bias of 0.0015 (in normalised depth) then raise offset scale to about 1.0 to 2.0; so `k_n` starts at 1.0 and is raised toward 2 only while acne persists. Offset is not free: it shifts the shadow [S1], hence component 4.
2. Slope-scale term in light-space depth: `slope = min(2.0, tan(theta))` times `w` [S4: "slope-scale bias should be proportional to the tangent ... normal bias ... the sine", and S4's helper clamps tan at 2]. At golden hour the ground is at theta of about 80 to 85 degrees (tan 6 to 11), so the clamp leaves residual acne; add component 3.
3. Receiver-plane depth bias, analytic from the geometric normal (our judgement, in the spirit of S2's ddx/ddy method but without derivatives): with light-space axes `x_l, y_l, L` and receiver plane normal `n`, the depth along L changes by `dz/dx_l = -dot(n, x_l)/dot(n, L)` and `dz/dy_l = -dot(n, y_l)/dot(n, L)` per metre. For a tap at light-space offset `(dx, dy)` metres from the centre, use `depth_tap = depth_center + dz/dx_l * dx + dz/dy_l * dy` (sign flipped for reverse mapping) plus a margin of 0.5 texel of the gradient. Clamp `|dz/dx|` to about 8 to stop blow-ups at true grazing. S2: a plane-fit bias is "the only technique that works to remove self-shadowing artifacts without causing Peter Panning" for very large kernels; S4 found it hard to combine with hardware 2x2 PCF taps (the unit takes one reference depth per tap), so use it per TAP CENTRE in the optimised PCF and per sample in Vogel PCF; the within-tap error is covered by a margin of one texel of slope.
4. Cascade-to-cascade interpolation of bias magnitude across the blend band, so the shadow shift between cascades is not visible [S4].
Also gate the sun term by the geometric normal: `sun *= smoothstep(0.0, 0.08, dot(ng, L))` (our judgement) to avoid sun leaking onto surfaces whose shading normal faces the sun while the true surface does not.
Constant bias: about 1 to 2 normalised-depth ULPs of the cascade range; with D32 it is effectively 1e-5 of range (our judgement).

**3.1.6 Texture array vs atlas**
- Cascades: array (one layer per cascade, equal size). Per-layer render views are trivial in wgpu, no inter-tile bleeding for PCF, no UV scale/offset math. S2 used one big buffer only because PCF on arrays was a D3D10.1 feature [S2].
- Local-light shadows: separate 2D depth atlas (variable tile sizes). Keeps within the frozen "16 sampled textures per stage" limit [README]; the existing group 1 slots hold only one shadow texture, so adding the atlas means a new binding at the END of group 1 (index 10) and a note to the foundation owner (it is their file).
- Memory (derived): D32 2048^2 = 16 MB per layer, 4 layers = 64 MB; D16 = 32 MB. The Ultra preset in README (4096 x 4) would be 256 MB of D32, which is a lot of shared bandwidth on this iGPU; prefer 3072 x 4 or D16 at 4096 (128 MB) (our judgement).

**3.1.7 Update amortisation**
- Cadence (our judgement): C0, C1 every frame; C2 every 2nd frame; C3 every 4th frame (avg 2.75 cascades/frame).
- Rules that make it correct: (a) a skipped cascade keeps the exact matrix it was rendered with and the sampler uses THAT matrix (store per-cascade "rendered_view_proj" in ShadowData; do not recompute from the new camera); (b) a skipped cascade is fitted with a guard margin: `R_fit = R + margin` where margin = max camera travel over the cadence (e.g. 4 m at sprint 7 m/s over 4 frames at 60 fps is 0.5 m; use 3 m minimum for rotation of the frustum slice); (c) force a re-render when the camera leaves the guard band, when the sun direction changes by more than `texel_angle` (the angle a texel subtends at R: about `w/R`), when a CAST_SHADOW static instance appears/changes, or when a dynamic caster enters the cascade cylinder.
- Honest cost: dynamic casters (drones, walkers, projectiles) in cascades 2 and 3 will lag by up to 3 frames; at 60 fps that is 50 ms, visible only on fast movers at 60 m or more (our judgement). If that is unacceptable, split static/dynamic layers like DOOM does for local lights [S15: "The static portion of a depth map is cached... renders only the dynamic meshes' projection and composites the results"], at the price of a second depth layer and a min-composite pass.
- Time-of-day slider: sun moves continuously; set the re-render trigger on angle, not on frame count.

**3.1.8 Pitfalls and how to recognise them**
| symptom | cause | fix |
|---|---|---|
| Moire / stripes on flat ground (acne) in sun, worse in the afternoon | N.L small; slope clamp | analytic receiver plane (3.1.5), raise k_n, check geometric not shading normal |
| Shadows detached from feet, objects "floating" (Peter Panning) | bias too large, esp. far cascades | reduce k_n; far cascades need LESS metric slack than the formula gives when w is 25 cm; cap normal offset at 0.15 m in cascade 3 |
| Edge shimmer when rotating the camera | cascade size varying with orientation | sphere fit, constant R, snapping |
| Edge "swimming" when walking | no texel snapping or snapping on the wrong axes | snap in light space, not world |
| Seam line between cascades | different filter widths/bias | world-space kernel, blend band, bias interpolation |
| Long shadows from mesa/tower missing | near plane too close / caster culled | cylinder cull, caster-driven near_z |
| Whole cascade black beyond a distance | near/far wrong sign in reverse mapping | debug view of cascade depth; compare sign |
| Pop when the far cascade updates | amortised cascade re-fitted to the new camera | follow 3.1.7 rules |
| Shadow vanishes only on the viewmodel | viewmodel uses its own FOV/depth squeeze | sample with the TRUE world position from the instance matrix, never from depth |

**3.1.9 Validation checklist (screenshots/debug views)**
- Debug view 1: cascade index colour (4 colours) and the blend band; confirm the bands sit where the formula says (11/26/61/200 m for D=200).
- Debug view 2: per-cascade texel:pixel ratio heat map; gate <= 3.
- Debug view 3: raw shadow visibility without bias (expect acne) then with (no acne); capture a flat ground at sun elevation 6, 10, 30 and 60 degrees.
- Test: place a 1 m cube on flat ground; contact edge must touch the cube (no gap > 1 texel in cascade 0), and the cube shadow must not wobble while the camera strafes 10 m (snapping test).
- Test: rotate the camera in place 360 degrees; sample the visibility of a fixed ground point: constant to 1e-3 (stability test).
- Test: static scene, standing still, capture 120 frames: image difference must be 0 apart from TAA jitter (stable under temporal filtering).
- Numeric unit test (CPU): all 8 corners of each slice inside its sphere; snapping increments are exact multiples of w.
- GPU timings via `timing::pass_names::SHADOWS`: target <= 1.4 ms at High for the depth passes at 1920x1200 on battery.

### 3.2 Shadow filtering

**3.2.1 Optimised PCF (Castano / Witness), exact recipe [S4]**
Idea: a separable (N x N) tent/Gaussian-like kernel needs only (N/2 x N/2) hardware-bilinear compare taps if each tap's position and weight are adjusted by the sub-texel fraction. S4 reports 10 to 20% faster than the Gather4 formulation on GTX 480 and Intel HD 4000 and that it works on a wider range of hardware.
5x5 kernel with integer weights (1,3,4,3,1) (a crude Gaussian, total weight 12 per axis, 144 in 2D) -> 3x3 = 9 taps:
```
// uv_t = shadow_uv * shadow_size                       (texel units)
// base = floor(uv_t + 0.5);  s = uv_t.x + 0.5 - base.x;  t = uv_t.y + 0.5 - base.y
// B    = (base - 0.5)                                    (texel units)
uw0 = 4 - 3*s;  uw1 = 7;  uw2 = 1 + 3*s;            vw0 = 4 - 3*t;  vw1 = 7;  vw2 = 1 + 3*t;
u0 = (3 - 2*s)/uw0 - 2;  u1 = (3 + s)/uw1;  u2 = s/uw2 + 2;      (same for v with t)
vis = sum_{i,j} uw_i * vw_j * compare_tap((B + vec2(u_i, v_j)) / shadow_size, depth_ref)
vis /= 144
```
The weight/offset formulas are S4's. The base/s/t convention (`base`, `B`) is mine; I verified numerically (random field, random fractions) that it equals the 5-tap kernel applied to 5 hardware-bilinear samples at integer offsets, to 6 decimals (derived). Add this as a CPU unit test next to the shader: weights sum to 144 and a constant field returns exactly 1.
For other kernel sizes: the same derivation with weights (a, b, c, b, a) gives `u = (b + a*s - b*s)/(a + b - b*s)`, `w = a + b - b*s` for the first tap [S4]. A 3x3 kernel (weights 1,2,1) with 2x2 = 4 taps is the Medium setting; a 7x7 kernel with 4x4 = 16 taps is Ultra for the far cascades.
Per-tap depth reference with the receiver-plane slope from 3.1.5 evaluated at the tap centre.
Kernel radius in world units: `texel_radius_i = filter_world_radius / w_i`; with a fixed 5x5 the world radius per cascade is `2.5 * w_i`, which grows with the cascade (0.036 m, 0.085 m, 0.2 m, 0.65 m); this is acceptable for cascades 2/3 where physical penumbra is larger or comparable, which is why those use the fixed kernel [S1 keeps kernels fixed in world space for the non-fixed modes and notes FixedSizePCF is the exception; our choice].

**3.2.2 PCSS-lite for cascades 0 and 1 (our judgement from S26's concept; S26 NOT READ)**
1. Blocker search: 6 taps on a Vogel disk of radius `search_texels` = (max_penumbra_world / w_i), reading depth values via `textureLoad` or a non-comparison sample on the same texture (wgpu allows binding the depth texture a second time with a non-filtering sampler for raw depth, or use `textureLoad` on the depth view, `texture_depth_2d_array` supports it). Average only blockers (stored depth closer to the sun than the receiver depth; in reverse-Z: `stored > depth_ref`).
2. Blocker distance in metres: `dz = (stored_avg - depth_ref) * depth_range_i`. Penumbra width (world) `W = dz * tan(sun_angular_diameter)` with `tan(0.53 deg) = 0.0093`; this is the parallel-planes formula for a distant disc source [S26 concept; constants S11].
3. Filter radius in texels = clamp(`0.5 * W / w_i`, 1.0, 12.0) (clamp is our judgement, bounds the cost); filter with 12 to 16 hardware-compare taps on a Vogel disk (below).
4. If no blockers found: return 1.0 with no filtering taps (this early-out takes the most pixels).
5. Examples: caster 2 m away: 1.9 cm penumbra; 20 m: 19 cm; 100 m: 0.93 m (derived).
Cost: 6 blocker + up to 16 filter taps for pixels near shadow edges only; interior of lit/shadowed areas drops out after the blocker search (6 taps).
Light-leak pitfall at low sun: blocker search radius must grow with penumbra; use a fixed search radius = 8 texels in cascade 0/1 and accept it for first version.

**3.2.3 Vogel disk + interleaved gradient noise + TAA**
- Vogel/golden-angle disk: `r_k = sqrt((k + 0.5)/N)`, `theta_k = k * 2.39996323 + phi`, offset = `r_k * radius * (cos theta_k, sin theta_k)` (standard; the golden angle 2.39996323 rad is textbook, our knowledge, not from a fetched source).
- Per-pixel rotation `phi = 2*pi*IGN(pixel)`. IGN (Jimenez): `ign = fract(52.9829189 * fract(0.06711056*x + 0.00583715*y))` [S23]. Temporal: offset both x and y by `5.588238 * (frame % 64)` before the formula [S23: "wrapped with modulo 64"].
- Why: S22 states CoD: AW used an 8-tap filter with IGN plus a spiral pattern, "increases the temporal stability (like dither approaches) while still generating a rich number of penumbra steps (like random approaches)". With TAA this converges 12 to 16 taps/frame to roughly 100+ effective samples/pixel (our judgement; TAA history clamp can fight noise on thin features: validate).
- Pitfall S1 reports: random per-pixel rotation shows a tiling noise pattern when the camera moves and is "not optimal"; S4 reports noise "stood off" against smooth stylised content. Our scene is high-frequency textured and has TAA, so the noise is acceptable (our judgement); if screenshots show crawling noise, lock IGN's frame offset or use a spatial 4x4 Bayer-IGN hybrid.
- Don't use IGN rotation inside the optimised PCF path; that kernel is fixed-grid.

**3.2.4 EVSM / MSM and others: summary and verdict**
| technique | numbers from the source | verdict for Arc 140V |
|---|---|---|
| Hardware 2x2 PCF (1 tap) | baseline | Low preset only; edges stair-step at the near cascades |
| Grid PCF with NxN taps | adds 2 to 3 ms at max filter at 1080p on an AMD 7950 [S1] | too slow |
| GatherCmp fixed-size PCF | 2x2 to 7x7 adds only about 0.4 ms [S1] | WGSL has `textureGatherCompare`; the Witness version is 10 to 20% faster [S4]; use the Witness form |
| Random disc PCF | noisy, "not great" tiling pattern [S1] | OK only with TAA + IGN as in 3.2.3 |
| VSM/EVSM | no bias tuning, but 2 to 4 float32 channels, MSAA, mips: EVSM4 2048^2 4xMSAA + mips + 8xAF + 9-texel filter cost +11.5 ms over 7x7 PCF; 1024^2 4xMSAA about +3 ms [S1]; light bleeding when occluder-to-receiver depth range is large (S1) | reject: bandwidth, memory (4 x f32 x 4 cascades), low-sun long depth ranges are the bleeding case |
| MSM | 16-bit quantised variant exists, needs moment bias 0.001 to 0.003 (32 bit) [S1] | reject: same reasons, plus tuning |
Pre-filtered shadow maps do give correct sun softness and no acne, but only by spending bandwidth we do not have; our physically correct softness comes from PCSS-lite where it is visible (near field).

**3.2.5 Cost notes (Arc 140V)**
- Intel guidance (Xe-HPG, directional only, S24): prefer `sample_l`-style sampling over gradient sampling (`sample_d` throughput drops to a quarter), avoid flow control on non-uniform values, small branches may be better flattened, extended math ops (log/exp/rsqrt/sqrt) issue at 2 per VE-clock vs 8 for FMAs (so avoid `pow`, `sqrt` in the per-tap path: precompute `sin(theta)`, `tan(theta)` once per pixel), `FP16` runs at double rate (use `f16` only if wgpu `SHADER_F16` is available and tested; not required).
- A divergent branch only on the blend band and the penumbra early-out is acceptable; neighbouring pixels share cascade and edge status so SIMD16/32 groups mostly stay coherent (our judgement).
- Half-resolution fallback (Low/Medium and "dynamic resolution emergency"): evaluate the sun shadow into a half-res R8 mask in the prepass pipeline (reads depth + normal) and bilateral-upsample [S29 section 7.1: joint-bilateral upsampling with normal and position weights]. Not recommended before measuring; it adds a full-screen pass.

**3.2.6 Validation**
- Reference image: render the same view with 64-tap Vogel + 8x TAA accumulation off a 4096 map; compare L1 diff of each mode; the optimised PCF 5x5 should be within 2% of a brute-force 5x5 weighted compare at identical coordinates (unit test).
- Penumbra test: 1 m wide wall on flat ground, sun elevation 30 degrees: measured penumbra at 2 m, 10 m height tower should grow linearly (0.0093 x distance), visible as a gradient from crisp contact to soft far edge.
- Filter-kernel invariance across the cascade seam: a straight shadow edge crossing from cascade 1 to 2 should keep the same visual width within 20%.
- Screenshot A/B per preset at 1920x1200 and 100% crop; capture a moving camera sequence and check that noise is not visible as crawling (TAA on).

### 3.3 Screen-space contact shadows

**3.3.1 What they are for here**: ground small props (shells, rocks, bolts, cable runs), thicken far-cascade detail, and put the weapon viewmodel and held objects in contact with surfaces [S7: "complement shadow maps, capturing small details that would be exceedingly difficult to capture with traditional, non-ray traced methods"; Days Gone used it so that "distant tree shadows ... are screen space shadows" and the scene is "much flatter" without them].
They can NOT replace shadow maps: disocclusion artefacts are "a fundamental limitation" [S7].

**3.3.2 Geometry of the ray (S7, slides 12 to 19)**
- A straight 3D ray toward a point light projects to a straight 2D line in screen space, and the stored depth interpolates linearly along it (the reverse-Z infinite projection's z/w is affine in screen space); the ray converges to the projected light coordinate; when the light is behind the camera plane (w < 0) the rays diverge from it instead [S7].
- For the sun (a direction) project `P` and `P + L * ray_len` with `ray_len` about 1 to 2 m (see below) into clip space and march between the two; clip the end point against the near plane if its w <= 0; skip the pixel if the segment starts behind the camera.
- With reverse-Z NDC depth z_ndc = near / z_view (our derivation for the infinite reverse projection, `glam::Mat4::perspective_infinite_reverse_rh`). The sample depth to compare is the linearly interpolated ndc z along the segment; a sample is an occluder if its stored depth is GREATER than the ray depth by more than a thickness window in view space (closer to the camera). Convert the test to view depth `near / d` to apply a metric thickness.

**3.3.3 Algorithm (single compute or fullscreen pass at render resolution, after the prepass, before forward)**
1. Skip: sky (depth == 0), viewmodel pixels (clip depth in [0.9, 1.0]; with near = 0.05 an unsqueezed scene point can only reach d = 0.9 at 5.6 cm from the camera, so the test is unambiguous) (derived; viewmodel depth is compressed, so its screen-space geometry is not consistent with the world; S7 does not discuss this, it is our issue).
2. Compute start `P_ws` from depth (use `inv_view_proj_nj`, the unjittered, to avoid the sample swimming with TAA jitter, or jittered inverse consistently with the sampled depth; pick one and use it for BOTH start and march).
3. Steps `N` (High 16, Ultra 24 to 32); step positions `t_k = (k + ign) / N` of the segment with IGN jitter [S22/S23 for IGN]; at each step load `depth[xy_k]` (use `textureLoad`, no filtering).
4. Occlusion test with view-space thickness `T`: occluder if `0 < (ray_z - sample_z) < T` in view depth, where ray_z is the ray's view depth at the step and T = about 0.15 m + 0.02 * ray_z (starting values; our judgement). Larger T = thicker haloes; smaller T = light leaks under thin objects.
5. Edge fix from S7 (slides 20 to 22): marching one sample per pixel with a hard depth step produces projecting aliasing "individual samples should not fully shadow"; Bend's answer was an edge-aware manual bilinear filter on every sample with a threshold test to detect real edges. A cheaper variant for us: soft occlusion, each step contributes `saturate((ray_z - sample_z) / T_soft)` shaped as a smoothstep over [0, T], and the result takes the maximum along the ray; then TAA averages.
6. Output: `vis` in R8Unorm (or R16F) at render res. `sun_shadow()` multiplies `min(cascade_vis, contact_vis)` (min, not product, to avoid double darkening where both agree; our judgement).
7. Ray length: sun elevation low means the screen-space line is long and nearly horizontal; clamp `ray_len` in WORLD metres (1.5 m default, 0.6 m on the viewmodel's receiving surfaces, 4 m Ultra) so the cost is bounded and haloes stay small (our judgement). The cascades carry the long shadows.

**3.3.4 Bend's performance trick, and whether we copy it**
- Slide 24 to 28 [S7]: neighbouring pixels' rays toward the same light point can be aligned by shifting each pixel's ray origin within the pixel, then a 64x1x1 wavefront maps all threads to ONE ray: each thread does one bilinear edge-detect+blend, stores it in groupshared (LDS), plus at least one extended sample, then all threads iterate the same samples from LDS. Per-sample cost is about 2 instructions plus LDS access: "less than 5 instructions per shadow sample"; 60 samples, PS5, 1440p, full coverage: 0.19 ms (wave32, occupancy tweaks) [S7].
- For us: this relies on a known wave size; Arc 140V waves are SIMD8/16/32 and vary per shader [S24: "wave width can vary across shaders from SIMD8, SIMD16, and SIMD32"], and S24 recommends thread-group sizes that are multiples of 32 and "linear access patterns suit a 64 x 1 x 1 group". The 64x1x1 mapping is compatible with Intel's guidance. But it is a lot of machinery for 16 to 32 samples; first version: the plain per-pixel march (3.3.3). If it costs more than about 0.5 ms at 1920x1200, adopt Bend's layout (Bend also released public code; I did not read it, S7). Do not copy their code; implement from the slide description.
- Bend's "Depth Bias" idea: Days Gone writes an additional 12-bit +/-8 cm high-frequency displacement term (from the material) into the depth texture so the micro-shadows of ground detail show up in screen-space shadows [S7 slides 32 to 40]. Our parallax materials (POM) do not write depth (README known limitation); a cheap analogue for us is to fold the parallax height into the contact-shadow start position: `P_start += n * (height - 0.5) * height_scale * metres_per_uv` for the 12 to 28 m range where POM is active (our judgement; skip at first).

**3.3.5 Pitfalls**
| artefact | cause | fix |
|---|---|---|
| Dark halo around thin objects | thickness too large or no thickness | thickness window, soft falloff |
| Light leaking under chairs/beams | thickness too small | per-material thickness later |
| Noise/shimmer on ground | start-pixel aliasing | IGN jitter + TAA; edge-aware sample from S7 |
| Shadows pop when the occluder leaves the screen | fundamental (S7) | keep ray length short; rely on cascades |
| Shadow streaks around the viewmodel | viewmodel depth squeeze | exclude pixels with depth >= 0.9; also exclude them as occluders for world pixels (they sit at compressed depth, so the world pixel march must treat samples with depth >= 0.9 as sky/empty) |
| Self-shadow acne on slopes | start inside surface | start offset along the normal 1 to 2 cm, per-step bias increasing with t |
| Constantly dark at sun below the horizon | no sun | skip when `sun_dir.y < 0.02` |

**3.3.6 Validation**: a row of 1 cm to 20 cm rocks on flat sand at low sun: each needs a tapering contact shadow; rotate the camera 90 degrees: shadow must not disappear except at screen edges; step count sweep 8/16/24/32 at 100% crops; toggle viewmodel on/off: no change in world pixels; GPU time at 1920x1200 with `contact_shadows` = low/high.

### 3.4 Clustered forward shading

**3.4.1 Grid (derived constants unless tagged)**
- Tiles 64 px (render resolution): 30 x 19 at 1920x1200 (1200/64 = 18.75). Slices: 24. Clusters: 13,680. Frame cost: the grid fill is CPU, buffers are small (below).
- Reference sizes: DOOM 16 x 8 x 24 = 3072 with exponential depth and up to 256 lights/decals/probes per cluster [S15]; Ortiz 16 x 9 x 24 [S16]; Filament uses 16 lights per froxel in its sample listing [S8]; Olsson's near-cubical formula [S12]: `depth index k = floor(log(z_vs/near) / log(1 + 2 tan(theta)/S_y))` where S_y is the number of screen tiles in Y and `2 theta` the vertical FOV. For our grid (S_y = 18.75, tan(35 deg) = 0.7) the cubical formula wants 7.5% depth growth per slice, i.e. about 99 slices for [0.1, 128] m: far too many; 24 slices with 21% growth per slice makes cells elongated in depth but fine for lights whose radius is 5 to 60 m (our judgement).
- Depth range: use a cluster near of 0.1 m and far of 128 m, everything beyond lands in the last slice (lights with radius up to 60 m exist, camera far is infinite, so clamp). Filament's "special first froxel" fix [S8]: simple exponential spends half the slices in the first few metres, so the first slice covers [near, sn] with sn about 1.5 m and the remaining 23 slices are exponential over [sn, far].
- Slice formula, Filament form [S8]: `slice = floor(max(log2(z/f) * (m-1)/(-log2(sn/f)) + m, 0))` with m = 24, f = 128, sn = 1.5, z linear view depth (clamp to m-1). Check: z = sn -> slice 1; z = f -> slice m (clamp). With 3.59 slices per doubling the per-slice growth is 21% (derived).
  Equivalent scale/bias form [S16]: `slice = floor(log2(z) * scale + bias)`, `scale = m/log2(f/n)`, `bias = -m*log2(n)/log2(f/n)`. Precompute `scale, bias` on CPU into Globals or the cluster header.
- Reverse-Z infinite: `z_view = near_proj / frag_depth` where `frag_depth = @builtin(position).z` and `near_proj` = `G.camera_pos.w` (0.05) (derived from the projection: z_ndc = near/z_view). NOTE `position.z` in the forward pass is depth-EQUAL against the prepass and jittered; both are fine. Do NOT read the depth buffer in the fragment shader.
  Fragment slice: `slice = u32(clamp(log2(near_proj / frag_depth) * scale + bias, 0.0, 23.0))` (use `max(frag_depth, 1e-6)`).
- Tile index: `tile = vec2<u32>(frag_pos.xy) / 64u` (render-resolution pixels; if render_scale < 1 the grid is rebuilt with render size, README targets are render resolution). `cluster = tile.x + tile.y * 30 + slice * 30*19`.

**3.4.2 CPU light binning (clusters.rs `prepare`) [S8 CPU assignment, S14 pseudo-code, S15]**
- S8: CPU assignment "rasterizes" each light into froxels instead of looping all lights per froxel, gives tighter culling than the GPU variant, and "can also more easily generate a packed list of lights". S14 pseudocode: one job per depth slice; for each y in [MinY,MaxY) and x in [MinX,MaxX): test the item (N planes) against the cell AABB, register on hit. S15: DOOM does this on CPU for lights, decals, and cubemaps and stores indexed lists in GPU buffers.
- Steps per light (56 lights, trivial cost, microseconds):
  1. Bounding sphere in view space: point light: centre `P_view`, radius `r`. Spot: use the cone's bounding sphere (derived). Cone apex at origin, axis D, slant length r (the range), half-angle theta: base circle at height `h = r cos(theta)` with radius `rho = r sin(theta)`. If `theta >= 45 deg` the minimal sphere is centred at `apex + D*h` with radius `rho`; else it is centred at `apex + D * r/(2 cos(theta))` with radius `r/(2 cos(theta))` (sphere through the apex and the base circle) (derived).
  2. z range: `[zc - R, zc + R]` -> `slice_min`, `slice_max` via the slice formula (clamp; if `zc - R < near`, slice_min = 0).
  3. Screen rectangle: if `zc - R <= near_proj` (sphere crosses the camera plane) use the whole tile range; else project the 8 corners of the sphere's view-space AABB, take the min/max NDC, convert to tile indices (conservative, our judgement; the exact tight bound is the 2D polyhedron projection method, not read).
  4. For each slice in range, for each tile in the rect: sphere vs cell AABB test. Cell AABB in view space: for slice [z0, z1] and tile NDC bounds [x0, x1]: `x_view in [min(x0*z0, x0*z1)*tx, max(x1*z0, x1*z1)*tx]` where `tx = tan(fov/2)*aspect`, similarly for y (the min/max over z0, z1 handles sign). Test: squared distance from sphere centre to the AABB <= R^2.
  5. Spot only (optional refinement): reject cells entirely outside the cone using the axis-plane test: if the cell's bounding sphere centre is farther than `(R_cell + ...)` from the cone surface; for 56 lights the bounding sphere is enough (our judgement).
  6. Append the light index to the cell's local list while count < cap; if the cap is exceeded, keep the N lights with the largest estimated contribution `I_i/(d_i^2)` at the cell centre, and increment an overflow counter shown in the debug HUD.
- Light order within each list: descending contribution so that the per-pixel loop can break early on negligible lights (our judgement).
- Pre-pass in `prepare` already feeds the light count to globals [README: clusters.prepare runs first]; no ordering change needed.

**3.4.3 Data layout (clusters buffer, `array<u32>` after dims)**
```
header (8 u32):  [tiles_x, tiles_y, slices, tile_px, scale_bits, bias_bits, near_bits, max_per_cluster]
ranges[ N_clusters ]: u32 = (offset_into_index_list << 8) | count        // count <= 255 by construction
indices[]: u8 light indices packed 4 per u32 (light_buf capacity 256 fits u8 exactly)
```
- 13,680 clusters x 4 B = 55 KB header table; index list at an average of 6 lights = 82 k entries = 20 KB packed (derived). Total < 100 KB: it stays in L2 across the frame; per-pixel reads are one u32 range load + ceil(count/4) index loads + the light struct loads (light_buf is already 64 B per light, 4 vec4).
- Use f32 bit patterns via `bitcast` for the float header values or put them in Globals; both fine. Rewrite the whole buffer each frame via `queue.write_buffer`; group 1 is rebuilt each frame anyway [README].
- Offsets are exclusive prefix sums computed on the CPU after counting (two-pass: count then fill), which gives one contiguous list without atomics.
- GPU variant for later (not needed at 56 lights): S16 compute binning: one thread per cluster over a 16x9x24 grid; S16 dispatches it "six times because each thread group contains four z slices (24/4 = 6)", with shared memory holding a batch of lights loaded once per group, a per-cluster local index array, then an `atomicAdd` on a global index counter to get the offset and write `(offset, count)` to the grid. Switch to this only when light counts exceed about 500 (our judgement). Intel guidance for such a shader: group sizes multiple of 32, avoid >= 256 threads per group, keep data in registers rather than SLM where possible [S24].

**3.4.4 Per-pixel loop (local_lights.wgsl `eval_local_lights`)**
```
let c  = cluster_index(frag_pos, frag_depth);
let r  = clusters.data[HDR + c];          let off = r >> 8u;  let n = r & 255u;
for (var i = 0u; i < n; i++) {
  let k = off + i;
  let li = (clusters.data[IDX_BASE + (k >> 2u)] >> ((k & 3u) * 8u)) & 255u;
  acc += eval_light(light_buf.lights[li], ...);
}
```
- Early outs inside `eval_light`: skip if `dot(L,L) > radius^2`, spot cone test before the BRDF (scale/offset form below), `NoL <= 0` (geometric), `shadow` only for lights with `casts_shadow` and a tile.
- `n` is uniform across a 64x64 tile only if the cluster is the same; at tile boundaries neighbouring lanes differ: expected, harmless. DOOM runs "for each light in cell { early out fragment check; Compute BRDF / Apply Shadows; Accumulate lighting }" [S14].
- Keep the loop un-unrolled; WGSL loops with a dynamic bound are fine; avoid early `break` on non-uniform conditions that also guard barrier-like operations (derivatives): compute specular AA derivatives BEFORE the loop.

**3.4.5 Typical sizes and caps (summary)**
| item | value | source |
|---|---|---|
| tile size | 64 px (this level), DOOM about 120 x 150 px | our judgement; S15 |
| slices | 24 | S15, S16 |
| lights per cluster cap | 32 default, 16 Low | S8 uses 16; S15 uses 256 |
| lights total | 256 buffer capacity, 64 used | README |
| binning | CPU for <= 256 lights | S8; our judgement |

**3.4.6 Shadowed local lights (cheap version)**
- Choose up to K = 4 shadow-casting spot lights per frame by score = `I / max(d^2, 1) * visibility` (inside frustum, nearest first); stable selection with hysteresis (a light keeps its tile until it drops out of the top 6) to avoid flicker (our judgement).
- Atlas: 2048 x 2048 `Depth16Unorm` containing four 1024 tiles, or 512 tiles for lights beyond 40 m. DOOM keeps all shadow maps in one 8k x 8k atlas, resolution varies with distance to the camera, static portions cached, only dynamic casters re-rendered [S15]; the number of shadowed lights and per-light size were not given there.
- Projection: perspective, reverse-Z, finite far = light radius, fov = 2 x outer cone angle (clamp to 120 degrees; wider spots fall back to unshadowed). Compare function `GreaterEqual` as for the sun; sampler shared.
- Bias: normal offset = `texel_world_at_d * k_n * sin(theta)` where `texel_world_at_d = 2 d tan(fov/2) / tile_res`; slope term as 3.1.5 with the distance-scaled texel.
- Filter: Witness 3x3 (4 taps) per shadowed light; interior spots at distance rarely need more.
- Caching: render the tile once, re-render only when a dynamic caster enters the cone-bounding sphere or the light moves (S15: "If a moving enemy is under the light, the map is regenerated"). Sodium pylon lamps are static; the per-frame cost is then about zero.
- Point lights (interior beacons, bunker lights): no cube maps in v1. Mitigate leaking through walls with a "zone id" (CPU-side: light and receiver instance share an interior volume id; the loop skips lights whose zone does not match) (our judgement; needs a per-instance zone field, tell the foundation owner). Anything better (cube-face spot atlases for 6 faces) costs 6 tiles per light: not worth it until profiling shows budget.
- Pitfall: a spot atlas tile sampled outside its tile border by the 4-tap PCF. Keep a 2 texel guard around each tile and clamp the UV to the tile interior.

**3.4.7 Validation**: debug view "lights per cluster" (heat map, 0 to 32); debug view slice index with alternating colours (every 8 slices looped, as S16 does); correctness test: for a fixed camera, brute-force evaluation of all 56 lights vs clustered must be pixel-identical (diff = 0 except float order); stress: place 56 lights inside one tile column and confirm overflow handling prints a warning; frame time with clusters on vs off in the real level (forward pass today 10 ms with POM and 56 lights brute force).

### 3.5 PBR correctness

**3.5.1 BRDF (reference form) [S8 listing, S11, S10]**
```
alpha = perceptual_roughness^2                    // perceptual roughness clamped to >= 0.045 for analytic lights [S8 fn., S11]
D_GGX(NoH) = alpha^2 / (PI * ((NoH*alpha^2 - NoH)*NoH + 1)^2)
V_SmithGGXCorrelated(NoV, NoL) = 0.5 / (NoL*sqrt((NoV - NoV*alpha^2)*NoV + alpha^2) + NoV*sqrt((NoL - NoL*alpha^2)*NoL + alpha^2))
F_Schlick(u) = f0 + (f90 - f0) * (1-u)^5                     // u = LoH for lights; f90 = saturate(50 * f0.g) [S8 specular micro-occlusion]
Fd = diffuse_color / PI                                        // Lambert [S8]; Frostbite uses Disney with renormalisation [S11], not required
NoV = abs(dot(n,v)) + 1e-5                                     // [S8]
```
Notes: Karis used a Schlick-Smith with k = (roughness+1)^2/8 for ANALYTIC lights only and warned it must NOT be applied to IBL (too dark at glancing angles) [S10]. We are on the correlated-Smith form from S8/S11, consistent with the engine today (README).
Fresnel Spherical-Gaussian variant: `F0 + (1-F0) * 2^((-5.55473*VoH - 6.98316)*VoH)` [S10], a small ALU saving on Xe2 where `pow` is 8 cycles [S24 Table 2]; replace `pow(1-u,5)` with `x=1-u; x*x*x*x*x` (4 multiplies) is even cheaper (our judgement).

**3.5.2 Energy conservation and multiscatter**
- Energy loss is the roughness-dependent darkening of single-scatter microfacet models; metals suffer most; white furnace test: metal F0 = 1 must be invisible against a white environment at all roughness [S8].
- Direct lights [S8, listing]: `Fr_total = Fr * (1 + f0 * (1/dfg.y - 1))` where `dfg.y` is the second channel of the split-sum LUT (`r` term; the engine's `Surface.energy_comp` already does this).
  Kulla/Conty's original needs E(mu) tables of 32 x 32 and an `E_avg` table of 32 entries [S18]; Lagarde/Golubev simplified Favg to f0 [S8].
- IBL [S17, GLSL listing 2, dielectrics]: 
  ```
  Fr  = max(vec3(1 - roughness), F0) - F0;           kS = F0 + Fr * pow(1 - NoV, 5)
  f_ab = dfg_lut(NoV, roughness);                      FssEss = kS * f_ab.x + f_ab.y
  Ess = f_ab.x + f_ab.y;  Ems = 1 - Ess;  Favg = F0 + (1 - F0)/21;  Fms = FssEss * Favg / (1 - (1 - Ess) * Favg)
  Edss = 1 - (FssEss + Fms * Ems);  kD = albedo * Edss
  out = FssEss * radiance + (Fms * Ems + kD) * irradiance
  ```
  (conductors: same without `kD`: `FssEss*radiance + Fms*Ems*irradiance`). Note the first line is a roughness-dependent Fresnel (Lazarov) that stops rough dielectrics getting a Fresnel rim that is too bright, `roughness` here is the perceptual one [S17]. Replace the engine's "Lambert weighted by (1-F)" for ambient with `kD` above: it conserves energy and costs 8 ALU ops. `Surface` has `dfg`, so no new LUT.
- Test with the white-furnace environment (uniform radiance 1, no sun): spheres with F0 = 1, albedo 0, roughness 0..1: pixel value should be 1.0 +/- 0.02 for all roughness (single-scatter version drops to about 0.8 or lower at roughness 1 [S8 figures]); dielectric albedo-1 sphere: also about 1.

**3.5.3 Specular occlusion and horizon handling**
- Lagarde (as in S8 and S11): `spec_occ = saturate(pow(NoV + ao, exp2(-16*roughness - 1)) - 1 + ao)`; returns the AO unchanged for rough surfaces, and reduces occlusion at normal incidence for smooth ones [S11]. Apply only to indirect specular. S11 notes it is "not physically based" but "visually pleasant" and S11 says to apply it even with SSR because cubemap leaks.
- Combining AO sources: `ao = min(material_ao, gtao)`, not the product, to avoid over-darkening [S8, citing Lagarde].
- Horizon: `h = saturate(1 + dot(r, n_shading)); spec *= h*h` where `r = reflect(-v, n)`; S8: "should be computed for direct specular too" [S8 Russell]; cheap, and it stops normal-mapped bumps from being lit from behind. Use the geometric normal in the same way for diffuse leak: `NoL_geometric` gate as in 3.1.5 (engine already has Jimenez horizon occlusion from the geometric normal [README]).
- Bent-normal/cone specular occlusion (GTSO) [S25] is the better upgrade when GTAO outputs a bent normal: NOT READ; leave to the GTAO owner.
- Micro-specular occlusion: `f90 = saturate(50 * f0.g)` [S8]; no real material has reflectance < 2%.
- Dominant direction: for rough surfaces the lobe center shifts away from the mirror direction toward the normal: `R_dom = lerp(N, R, smoothness * (sqrt(smoothness) + roughness))` with `smoothness = saturate(1 - roughness)` (Frostbite's simple fit, roughness = perceptual-squared alpha as in the listing) [S11 listing 22]. Use it for the cubemap fetch and for the area-light representative point. Cheap and visibly reduces "mirror look" on rough sand/concrete at grazing angles.

**3.5.4 Units, exposure, pre-exposure**
- Use physical photometric units for lights (so a 250 W lamp and the sun live in one consistent world) [S8, S11]:
  - Sun: illuminance E_perp in lux, perpendicular to the sun direction; `L_out = f(v,l) * E_perp * <n.l>` [S8, S11].
  - Point: `I = Phi/(4*pi)` cd; `E = I/d^2`. Spot (use the decoupled convention): `I = Phi/pi`, "as if the spot reflector would absorb light" so changing the cone angle does not change brightness [S8, S11 eq. 17]. The physically exact alternative is `I = Phi / (2*pi*(1 - cos(theta_outer/2)))` [S8, S11]; use it only if you want focused reflector lamps. Our sodium lamps: decoupled.
  - Sky/IBL in luminance cd/m^2 [S8 table].
- Exposure [S8]: `EV100 = log2(N^2/t) - log2(S/100)`; `exposure = 1 / (2^EV100 * 1.2)`; luminance from EV: `L = 2^(EV100) * 12.5/100`; `EV100 = log2(L * 100/12.5)` [S8, S11 K = 12.5].
  Sanity: EV100 14 sun-lit sand (albedo 0.3, E_h = 20,000 lx): L = 0.3*20000/pi = 1900 cd/m^2 -> EV = log2(1900*8) = 13.9 (derived).
- PRE-EXPOSURE (this is a must for Rgba16Float): S8: output of the lighting pass is multiplied by exposure so values fit in half floats; lights are pre-exposed at upload: punctual lights on GPU (or CPU), directional on CPU, IBL on CPU, emissive in the shader [S8]. Without it a 100,000 lx sun on a white diffuse surface gives L = 100000/pi = 31,800, which is already half of the fp16 maximum (65,504, S8 `MEDIUMP_FLT_MAX`), and any specular highlight blows past it: the GGX peak D at perceptual roughness 0.3 (alpha 0.09) is 1/(pi*alpha^2) = 39, and 39 x V x 1e5 lx easily exceeds 65,504 (derived), giving inf/NaN in bloom and TAA history. So: `light.color_intensity *= exposure` on CPU each frame using the EV of the current frame (auto-exposure result lagging one frame; our judgement).
  Interaction with the existing `G.sun_illum.w` ("exposure scale 2^bias"): replace that scale by `exposure` and let `post` apply only the REMAINDER (the delta between the pre-applied EV and the one the auto-exposure wants this frame) so exposure changes smoothly (our judgement; coordinate with post owner).
- Typical illuminance anchors (use as test conditions):
  | condition | value | source |
  |---|---|---|
  | clear sun perpendicular, midday | 105,000 to 114,000 lx | [S11 fn. 29]; measured 123,100 to 150,400 (sky+sun) perpendicular at midday, Stockholm July [S11 Table 11] |
  | sun perpendicular, 5 pm / 6:30 pm | 106,500 / 79,000 lx | [S11 Table 11] |
  | sky perpendicular at 5 pm / 6:30 pm | 36,000 / 20,000 lx | [S11 Table 11] |
  | sunrise or sunset on clear day (horizontal surface) | 400 lx | [S30] |
  | full daylight, not direct sun | 10,000 to 25,000 lx | [S30] |
  | dark limit of civil twilight | 3.4 lx | [S30] |
  | full moon, clear | 0.05 to 0.3 lx | [S30] |
  | starlight, overcast moonless | 0.0001 lx | [S30] |
  | golden hour here (sun 6 to 10 degrees, clear dry desert air) | E_perp 40,000 to 70,000 lx; sky horizontal about 5,000 to 12,000 lx | our judgement (between the 5 pm and 6:30 pm measurements and the sunset anchor; lower the multiplier with the atmosphere transmittance LUT) |
  | sun colour at sunrise/sunset | CCT 2,000 to 3,000 K | [S8 table] |
- Light anchors: 625 lm and 1200 lm household bulbs measure 50 lx and 95 lx at 1 m in Frostbite (I = 50 cd and 95 cd; vs. Phi/4pi = 49.7 and 95.5) [S11 Table 10]. High-pressure sodium: about 100 lm/W [S31], so a 250 W pylon lamp is about 25,000 lm lamp output before fixture loss (our arithmetic), I = Phi/pi = 8,000 cd with the decoupled spot convention (derived); E at 10 m = 80 lx; ground albedo 0.3 -> L = 7.6 cd/m^2 -> EV100 5.9 (derived). So the lamp is irrelevant at golden hour (80 lx vs about 5,000 lx) and dominant at night (EV 3 to 6): that is correct behaviour; if the design wants visible lamps at dusk, run auto-exposure and ramp the sun, not the lamp.
  Colour temperature: HPS about 2,000 to 2,500 K [S31 gives white HPS about 2500 K and sodium range 1,400 to 2,700 K]; low pressure sodium is 589.3 nm monochrome [S31], hard to reproduce in RGB. Convert CCT to linear sRGB using Krystek's rational fit in S8 (equations give u(T), v(T) valid 1,000 to 15,000 K; accuracy about 9e-5), convert xy to XYZ with Y = 1 and normalise by the max channel [S8].
  Rough linear-sRGB guides from S8's swatch table (sRGB-encoded hex values, convert to linear before using): sunrise/sunset sun #ffa64c, household tungsten #ffb05e, shaded outdoors #ebecff, partly cloudy sky #d6e0ff.
- Emissive surfaces that match their lights: a lamp head's emissive luminance must be the luminance that produces the light's intensity: one-sided Lambertian emitter `L = Phi / (pi * A)`; for a disk `L = Phi/(pi^2 r^2)`, for a sphere `L = Phi/(4 pi^2 r^2)` [S11 Table 12; example: 1,500 lm sphere r = 15 cm = 1,688 cd/m^2]. Frostbite's decoupled spot (`Phi = pi*I`) is exactly a disk emitter of area `pi r^2` seen head-on, so a 250 W sodium head modelled as a disk of r = 0.15 m has `L = 25,000/(pi^2 * 0.0225) = 1.1e5 cd/m^2` (derived); in exposure units at EV 5 this is hugely over-range: that is right, it saturates to white and feeds bloom. Emissive is stored in cd/m^2, multiplied by the frame exposure in the shader [S8 pre-exposed emissive]. If the emissive in the material is a normalised factor, multiply by a per-instance luminance computed from the light.

**3.5.5 Light falloff windowing and spot cone**
- Falloff [S8, S10, S11 agree]: `E = I / max(d^2, 0.01^2) * saturate(1 - (d/r)^4)^2` with `r` the influence radius; S10 variant: `saturate(1-(d/r)^4)^2 / (d^2 + 1)` ("the 1 in the denominator prevents exploding near the source; can be exposed as artist parameter"). Physical form (use the 1 cm clamp) keeps physical intensities.
  Implementation: precompute `inv_r2 = 1/r^2`; `f = d2 * inv_r2; w = saturate(1 - f*f); atten = w*w / max(d2, 1e-4)` [S8 listing; S11 listing 4 identical].
  Windowing keeps most of the influence unchanged [S10] but r must be at least where E falls below about 0.5 lx at night exposures else a visible disc edge appears at the cutoff; derive `r = min(designer_r, sqrt(I / E_min))`, E_min = 0.05 lx for night scenes (our judgement; fix the radius CPU-side because the cluster binner uses it).
- Spot cone: `cd = dot(-L_dir_light, l)`; `scale = 1/max(cos_inner - cos_outer, 1e-3)`, `offset = -cos_outer*scale`; `atten = saturate(cd*scale + offset)^2` [S11 listing 4; S8 same]. Precompute scale/offset on CPU, store in GpuLight. The squared smoothing is "to smooth the transition".
- Spot power: `I = Phi/pi` (decoupled) [S11 eq. 17]; the engine's `Light {intensity}` becomes `lumens`; document the conversion.

**3.5.6 Sphere and tube area lights for fixtures (representative point) [S10]**
- Sphere (lamp bulbs): irradiance of a sphere above the horizon equals a point light [S10], so only the SPECULAR needs a change. Closest point: `centerToRay = dot(L,r)*r - L; closest = L + centerToRay * saturate(R / length(centerToRay)); l = normalize(closest)` (L = vector from the shaded point to the light centre, r = reflection vector, R = sphere radius) [S10 eq. 11].
  Energy: moving the origin widens the lobe, so multiply by `(alpha/alpha')^2` (GGX normalisation) with `alpha' = saturate(alpha + R/(2*length(L)))` [S10: eq. 10 gives alpha' = saturate(alpha + sourceRadius/(2 distance)) for the widened distribution and eq. 14 "we divide the new widened normalization factor by the original" = (alpha/alpha')^2; my reading]. S10 explicitly rejects using only the alpha' widening for GGX ("very glossy materials appear rough") and uses representative point + normalisation.
  Use the dominant-direction `R_dom` from 3.5.3 in place of the mirror `r` for rough surfaces [S11].
  Horizon: below the horizon this over-brightens; clamp with `NoL` of `l` (approximate) [S10 accepts the inaccuracy]; S11 has exact horizon-aware sphere/disk illuminance listings (the "Listing 7" family), not needed for small bulbs.
- Tube/strip lights (interior fluorescent): irradiance integral of a segment with endpoints L0, L1 (relative to the shaded point): `irradiance = 2 * saturate( n.L0/(2|L0|) + n.L1/(2|L1|) ) / ( |L0||L1| + L0.L1 + 2 )` (the modified form that matches point-light falloff at zero length) [S10 eq. 16]. Representative point on the segment: `t = ((r.L0)(r.Ld) - (L0.Ld)) / (|Ld|^2 - (r.Ld)^2)` with `Ld = L1 - L0`, clamp t to [0,1], `l = normalize(L0 + saturate(t)*Ld)` [S10 eq. 19]; energy: multiply by `alpha/alpha'` (line normalisation, anisotropic GGX; alpha' as above with the length-dependent widening in 1D) [S10 eq. 20]. S10 admits the closest-point method flips abruptly when r points away from the segment ("we simply accept the artifact").
  A tube plus a sphere radius approximates a capsule; operations accumulate [S10].
- Cost: sphere adds about 25 ALU ops, tube about 45; only apply to the up to 8 nearest lights per pixel or to lights flagged "area" (our judgement). Sun as a disc for specular: S11 listing 6 (closest point on the disc of angular radius, `r_d = sin(angular_radius)`, `d = cos(angular_radius)`), S8 judges that the sun-as-disc "increase does not justify the cost"; at golden hour on glossy metal the sun reflection is an important look cue, so I'd use it for cascades 0-1 range only (our judgement), sun angular diameter 0.526 to 0.545 degrees [S11].

**3.5.7 Specular antialiasing (shimmer on normal-mapped metal)**
- Recommended: Tokuyoshi and Kaplanyan 2021 isotropic, from the interpolated/perturbed normal's screen derivatives [S20 listing 5]:
  ```
  SIGMA2 = 0.15915494   // = 1/(2*pi); earlier papers used 0.25 [S20]
  KAPPA  = 0.18
  dndu = dpdx(n);  dndv = dpdy(n);                       // n = the SHADING normal after normal mapping
  kernel_alpha2 = 2.0 * SIGMA2 * (dot(dndu,dndu) + dot(dndv,dndv));
  alpha2_filtered = saturate(alpha2 + min(kernel_alpha2, KAPPA));   // alpha2 = alpha*alpha (GGX roughness squared)
  ```
  [S20 listing 5; same constants are shipped as defaults variance 0.15, threshold 0.2 in Filament [S9] (similar scheme, original 2016 clamping)]. S20 reports overhead of about 0.1 ms for this normal-based isotropic variant (vs 0.4 ms axis-aligned and 0.5 ms non-axis-aligned) on their test (hardware not captured in what I read).
  In WGSL: compute `dpdx`/`dpdy` (or `dpdxFine`) once, outside any non-uniform branch; derivative uniformity rules apply [S32]. Apply to `alpha` before every `D_GGX` call, including analytic and IBL (for IBL, convert back to perceptual roughness for the mip LOD: `perceptual = sqrt(sqrt(alpha2_filtered))`, since alpha = perceptual^2 and alpha2 = perceptual^4; then `lod = perceptual * (num_mips - 1)`). Needs the world-space or view-space normal after normal mapping.
  The 2016 original [S19] additionally clamps the filter region extents and describes deferred storage of the filtered roughness; superseded in practice by S20 (S20 abstract: previous slope-space filtering "can produce noticeable artifacts because of an estimation error of derivatives... near edges and at grazing angles").
- Caveat for our asset pipeline: README says normal-map mips are renormalised; the variance a normal map loses at distance (which Toksvig-style filtering would have converted to roughness) is therefore lost. The screen-derivative filter above only sees what is on screen at the sampled mip. Toksvig-style roughness adjustment from the unnormalised mip normal length: NOT READ here, do not implement from this doc; alternative (our judgement): when generating each normal-map mip, store the variance into the ORM roughness mip (roughness_mip = sqrt(roughness^2 + 1 - |avg_n|)) as a one-time tool-side change. This is an open item for the foundation owner.
- Also keep `roughness >= 0.045` for analytic lights: S8 footnote (Frostbite clamps analytic-light roughness to 0.045 to reduce specular aliasing, with fp32).
- Recognise shimmer: single-pixel sparkling on bumpy metal when the camera moves; test: wavy metal plate at roughness 0.15 under the sun and one sodium lamp, fly 5 m forward at 4 m/s, record, compare with and without.

**3.5.8 Validation checklist (PBR)**
- White-furnace sphere grid (metal, dielectric; roughness 0 to 1): flat 1.0 +/- 0.02; with single-scatter only, visible darkening at high roughness [S8].
- Exposure consistency: sunlit grey card (albedo 0.18) at EV100 = 15 (E = 2^15*2.5 = 82,000 lx flat sensor [S8: E = 2^EV * 2.5]) should render about mid-grey after tonemap; check at golden hour EV about 12 to 13.
- Light-meter check: place a point light of 625 lm and read radiance at 1 m on a white Lambertian plane: E = 50 lx -> L = 15.9 cd/m^2 (derived from S11 Table 10); compare with debug read-back.
- Sphere light vs point light: with a glossy sphere under a bulb, the highlight should widen with R but keep its peak brightness roughly constant (S10 normalisation, figure checks) and diffuse level independent of R [S11 Figure 31 and eq. 38].
- Emissive match: a disk lamp's emissive surface on screen should have the same exposure-weighted value as the specular highlight a mirror would show of it (same luminance).
- Spot cone: inner/outer edge smooth, no visible ring; changing cone angle does not change brightness (decoupled convention).

### 3.6 Image-based ambient specular from a procedural sky

**3.6.1 Design**
Targets: plausible reflections on metal and wet-looking sand without baked cubemaps; sky + ground colour reflect; sun excluded (analytic). Runtime cost below 0.15 ms/frame amortised.
1. Sky cubemap `Rgba16Float`, 64 x 64 per face, full mip chain (7 mips) (size our judgement; Filament's sample assumes 256 with 9 mips [S8]; 64 is enough because the sky has no high-frequency content and the sun disc is excluded; use 128 if the cloud layer is included).
2. Fill: a compute pass (or 6 render passes) evaluates `sky_radiance(dir)` from the sky owner's model at each texel centre direction, in luminance units, pre-exposed. The sky-view LUT lookup [S28, sky owner] is the cheap way: it is already low-frequency. Directions below the horizon return the ground radiance estimate: `ground_albedo * (E_sun_perp * max(L.y,0) + E_sky) / pi` (our judgement; use `G.ground_ambient` as the lower-hemisphere colour). This gives the warm golden bounce light on the undersides of metal and on overhangs, which is a big contributor to the "grounded" look.
3. Update schedule: sun direction changes slowly; re-fill one face per frame (6-frame cycle) or fully when the sun elevation changes by more than 0.5 degrees; then prefilter chain follows (our judgement). Interpolate between old and new cubemap not needed at this rate.
4. Specular prefilter (GGX, split-sum LD term [S8, S10]): for each mip m with perceptual roughness `r_m = m / (num_mips - 1)` (Filament's linear mapping: `lod = 8 * perceptualRoughness` for a 9-mip map [S8], more generally `lod = perceptualRoughness * (num_mips - 1)` in S17), importance sample GGX with N samples (32 at High, 16 at Medium) and read the base cubemap at a mip chosen by filtered importance sampling [S21]:
   `SA_sample = 4*pi / (N * pdf)`, `SA_texel = 4*J / res^2`, `J = 1/(x^2+y^2+z^2)^(3/2)` for the cube-face point (x,y,z), `mip = 0.5 * log2(SA_sample / SA_texel)` [S21 eq. 4]. The pdf for GGX with `n = v = l` simplifications is `D(h) * NoH / (4 * VoH)`. Weight each sample by `NoL` [S21].
   Manson-Sloan's own method (quadratic b-spline recurrence + lookup tables) needs offline tables: 160 to 730 us for a full 128^2 cubemap on a GTX 980 [S21]; the importance-sampled baseline they compare against uses 32 samples with LOD selection [S21 Figure 1]. Our 64^2 version is about 4x smaller; estimate 0.05 to 0.15 ms on Arc 140V when done all at once (our judgement, measure).
5. Diffuse: 9 SH coefficients (L2) from the cubemap's 8x8 mip (project each texel with its solid angle), stored in a small uniform/storage buffer; evaluate irradiance in the shader [S8 `irradianceSH`, uses 9 coefficients; "We can use only the first 2 bands for better performance"] or use the existing `ambient.wgsl` hemisphere term and add the SH as a bounce term (sky owner owns ambient.wgsl; coordinate).
6. Split-sum evaluation (engine already has `Surface.dfg`) [S8, S10]: `spec = prefiltered(R_dom, lod(rough)) * (f0 * dfg.x + f90 * dfg.y)`; the combination with multiscatter is 3.5.2. The prefiltered tail assumes `V = N`, so grazing reflections are slightly wrong; use the dominant direction from 3.5.3 to reduce the error [S11].
7. Occlusion (the part that keeps reflections believable): `spec *= spec_occ(NoV, ao, rough) * horizon^2` (3.5.3) and, outdoors, additionally multiply by an "open sky" factor `sky_vis = saturate(0.35 + 0.65 * ao_directional)` (our judgement) or the sun-shadow-correlated trick: fade sky specular by `0.6 + 0.4 * sun_visibility` inside deep cast shadows (our judgement; wrong in theory, plausible in practice because shadowed areas are enclosed).
   Screen-space reflections [`ssr` setting] are the right correction where they exist; S11 notes the SSR term is more correct than specular occlusion but both are still needed to suppress cubemap leaks.
8. Interiors: the exterior sky cubemap lights the inside of bunkers incorrectly (looks like open sky inside). Add a per-instance or per-zone `interior_factor` (zone id from 3.4.6) to multiply the ambient by a dim interior ambient colour (our judgement). This is the commonest failure of a global-sky-only scheme.

**3.6.2 Cost and data**
| item | size | cost |
|---|---|---|
| cube 64x64x6 RGBA16F + 7 mips | 64*64*6*8 B * 1.33 = 262 KB | fill 24.6k texels sky eval ~ 0.02 ms |
| prefilter (32 samples/texel, all mips) | 33k texels total x 32 | 0.05 to 0.15 ms if done in one frame; amortise over 6 frames to 0.02 ms |
| SH | 9 x vec4 | negligible |
Binding: group 1 has `sky_lut_a`, `sky_lut_b`, `aerial_lut`; the cubemap needs one more slot (`texture_cube<f32>`) and the SH storage; both new slots at the END of group 1 (index 11 and 12) (foundation owner approval) (our judgement).
Sampler: `lin_samp` trilinear (mip filtering needs `mipmap_filter: Linear`; the current `lin_samp` is "linear clamp"; the filter mode for mips must be set). In WGSL `textureSampleLevel(env, lin_samp, dir, lod)`.

**3.6.3 Pitfalls**
- Sun disc inside the cubemap double-counts the sun; exclude it but keep the sky's near-sun aureole.
- Cubemap seams at low roughness: use WGSL `texture_cube` (hardware seam-handling) and keep mip 0 as the base for roughness 0.
- Reflection vector below the horizon at flat metal shows ground colour; if that is too dark/wrong at golden hour, the lower hemisphere estimate (ground radiance) is the lever.
- Banding at low luminance: Rgba16Float is fine; no RGBM.
- Time-of-day pop: smooth `sun_dir` change threshold; interpolate in time if updates are coarse.

**3.6.4 Validation**
- Chrome sphere (roughness 0, F0 = 1) shows sky gradient, horizon, ground colour; no seams; rough metal (0.2 to 0.6) shows blurred gradient, brightness similar to a diffuse reference.
- Rotate sun elevation 90 -> 5 -> -5 degrees: reflections warm, darken, then transition to night without a pop.
- A metal pipe inside a container must not mirror the open sky (interior factor).
- Diff the prefiltered mip result against a brute-force 1024-sample reference for 3 roughness values: mean L1 error < 5% (S21 Figure 1 gives L1 0.42 for 32 importance samples and 0.085 for their method on their HDR set, so 32 samples with mip LOD selection is a measured baseline).

### 3.7 Constants cheat sheet, hook ownership, and implementation order

Constants (source or "our judgement"; change only with a screenshot reason):

| constant | value | source |
|---|---|---|
| cascade count / distance | 4 / 200 m (High/Ultra) | README presets |
| split near (for the log term) | 0.3 m | our judgement (S6: tight near matters most) |
| split lambda | 0.8 | our judgement (S1, S5 for the blend concept) |
| cascade blend band | 10% of the cascade interval | our judgement (S2 concept) |
| shadow depth format | D32F High/Ultra, D16 Low/Medium | our judgement |
| normal-offset scale k_n | 1.0 start, up to 2.0 | S1 |
| constant depth bias | about 0.0015 of normalised depth as a starting point (S1, conventional-Z); ours is about 1e-5 of range in an ortho D32 | S1 / our judgement |
| slope clamp | tan(theta) clamped at 2; analytic plane gradient clamped at 8 | S4 / our judgement |
| optimised PCF weights | (1,3,4,3,1), divide by 144 | S4 |
| sun angular diameter / tan | 0.526 to 0.545 degrees / about 0.0093 | S11 / derived |
| PCSS-lite taps | 6 blocker + 12 to 16 filter; filter radius clamp 1 to 12 texels | our judgement |
| IGN | `fract(52.9829189*fract(0.06711056*x + 0.00583715*y))`, scroll 5.588238*(frame%64) | S23 |
| Vogel golden angle | 2.39996323 rad | standard |
| contact shadow steps / length | 16 / 1.5 m (High), 24-32 / 3 m (Ultra); thickness 0.15 m + 0.02*z | our judgement (S7 gives 60 px at 1440p on PS5) |
| cluster grid | 64 px x 24 slices (30x19x24), near 0.1, special first slice to 1.5 m, far 128 m | S8, S15, S16 / our judgement |
| lights per cluster cap | 32 (16 Low) | S8 (16), S15 (256) |
| Filament slice formula | `floor(max(log2(z/f)*(m-1)/(-log2(sn/f)) + m, 0))` | S8 |
| reverse-Z linear depth | `z_view = near / position.z` | derived from the infinite reverse-Z projection |
| falloff window | `saturate(1-(d/r)^4)^2 / max(d^2, 1e-4)` | S8, S10, S11 |
| spot cone | `saturate(cd*scale + offset)^2`, scale = 1/max(cos_in - cos_out, 1e-3) | S8, S11 |
| spot power | `I = Phi/pi` (decoupled) | S11 |
| point power | `I = Phi/(4 pi)` | S8, S11 |
| roughness floor (analytic) | perceptual 0.045 | S8 footnote, S11 |
| exposure | `1/(1.2 * 2^EV100)`; `EV100 = log2(L*100/12.5)` | S8, S11 |
| specular occlusion | `saturate(pow(NoV+ao, exp2(-16*rough-1)) - 1 + ao)` | S8, S11 |
| horizon | `h = saturate(1+dot(r,n)); spec *= h*h` | S8 |
| f90 | `saturate(50*f0.g)` | S8 |
| spec AA | sigma^2 = 0.15915494, kappa = 0.18 | S20 |
| dominant direction | `lerp(N, R, s*(sqrt(s)+rough))`, s = 1-rough | S11 |
| prefilter mip | `0.5*log2(SA_sample/SA_texel)` | S21 |
| IBL LOD | `perceptual_roughness * (num_mips-1)`; Filament 8*r at 9 mips | S8, S17 |

Hook ownership (README section 9) and what each owner touches:
- shadows owner: `passes/shadows.rs`, `shaders/shadow_sampling.wgsl` (`sun_shadow`), new `shadow_depth.wgsl`; needs (foundation approval) extra fields at the end of `ShadowData` (per-cascade texel_world, depth_range, rendered matrices, cascade blend params) and, for local-light shadows, a new group 1 binding at the end.
- clustered lights owner: `passes/clusters.rs`, `shaders/local_lights.wgsl`; `GpuLight` gets `spot_scale`, `spot_offset`, `inv_radius_sq`, `area` fields (sphere radius, tube length), a `shadow_tile` index; light units change from `intensity` to `lumens`/candela (foundation `types.rs` additive edit).
- sky/atmosphere owner: `ambient.wgsl` (`ambient_light`) and the sky cubemap + SH; the occlusion functions of 3.5.3 sit in `pbr.wgsl` (foundation-owned: request an additive edit).
- foundation owner: exposure/pre-exposure plumbing (3.5.4), `Surface` additions at the END only, specular AA call in the forward shader before the light loop, normal-map mip variance (3.5.7).

Suggested build order (each step is independently testable):
1. Pre-exposure + physical units on the existing brute-force path; white-furnace test (3.5).
2. Clusters (CPU) with the brute-force equivalence test; measure the forward pass.
3. Sun CSM: fit, snapping, bias, plain hardware PCF; debug views; stability tests.
4. Optimised PCF 5x5 and cascade blending; caster culling; amortisation.
5. PCSS-lite for near cascades; contact shadows; specular AA.
6. Sky cubemap + SH + specular occlusion; area lights; spot shadow atlas with caching.

---------------------------------------------------------------------------------------------------------------------------------

## 4. Scalability table

Shadow resolution rows follow the README presets (1024x2 @80, 2048x3 @110, 2048x4 @150, 4096x4 @220); contact-shadow row follows its table (Low off, Medium off, High low, Ultra high). Our proposals are marked; costs are estimates to verify.

| item | Low | Medium | High | Ultra |
|---|---|---|---|---|
| sun cascades x size @ distance | 2 x 1024 @ 80 | 3 x 2048 @ 110 | 4 x 2048 @ 150 | 4 x 3072 (or 4096 D16) @ 220 (README says 4096 x4; D32 would be 256 MB: our judgement, prefer 3072) |
| depth format | Depth16Unorm | Depth16Unorm | Depth32Float | Depth32Float (or D16 at 4096) |
| split lambda / near | 0.8 / 0.3 | 0.8 / 0.3 | 0.8 / 0.3 | 0.85 / 0.3 |
| amortisation | none (2 cascades) | C2 every 2nd frame | C2 /2, C3 /4 | C3 /2 (quality first) |
| sun filtering | 1 HW tap, no blend | Witness 3x3 (4 taps) all cascades, blend band | Witness 5x5 (9 taps) cascades 2-3; PCSS-lite 6+12 taps cascades 0-1 | PCSS-lite 8+16 taps cascades 0-2; Witness 7x7 (16) cascade 3 |
| bias | normal offset + slope | + analytic plane per tap | same | same |
| caster LOD bias / small-caster cull | 0.5 / 3 texels | 0.6 / 2 | 0.8 / 1.5 | 1.0 / 1 |
| contact shadows | off | off | 16 steps, 1.5 m | 24-32 steps, 3-4 m, edge-aware |
| clusters (tiles x slices, cap) | 64px x 24, cap 16 | 64 px x 24, cap 24 | 64 px x 24, cap 32 | 48 px x 24, cap 48 |
| local-light shadows | 0 | 1 spot, 1024 | 3 spots, 1024 | 4 spots, 1024, static cache + dynamic overlay |
| spec AA | roughness clamp 0.045 | + isotropic filter | + isotropic filter | + isotropic filter (axis-aligned variant optional) |
| multiscatter | direct only (energy_comp) | direct + IBL | direct + IBL | direct + IBL |
| area lights (sphere/tube) | off | sphere for the nearest 4 | sphere + tube nearest 8 | sphere + tube nearest 16 |
| sky cubemap | 32 px/face, 16 samples, SH only + 2 mips | 64 px, 16 samples | 64 px, 32 samples | 128 px, 64 samples |
| cube refresh | on sun change > 1 deg | 1 face / frame | 1 face / frame | full per frame on change |
| specular occlusion | Lagarde from AO | + horizon | + horizon | + GTSO / bent normal (S25 NOT READ) |
| expected shadow GPU ms (our estimate) | 0.5 | 0.9 | 1.4 (depth) + 0.8 (sampling) | 2.0 + 1.0 |

---------------------------------------------------------------------------------------------------------------------------------

## 5. Gaps (what I could not find or verify)

1. Valient, "Stable Cascaded Shadow Maps" (ShaderX6) and Killzone shadow talks: not available (S33 is a paywalled book). The sphere-fit + snapping description comes second-hand from S1. Castano's Part 2 (cascade placement and shadow rendering optimisations) was not located (S35).
2. Persson, "Practical Clustered Shading" (S13): the host served an anti-bot page to both curl and WebFetch. DOOM 2016 (S14) slides are mostly images; the quantitative DOOM numbers come from a third-party write-up through a summarising fetch (S15). Typical lights-per-cluster caps therefore rely on S8 (16), S15 (256) and our judgement (32).
3. Intel Xe2 / Lunar Lake: I found no Intel developer optimisation guide for Xe2. The only vendor guide read (S24) is for Xe-HPG (Arc A-series). Anything about shadow-sampling cost on the Arc 140V is therefore our judgement and must be measured. No public numbers for comparison-sampler throughput on Xe2 were found.
4. Reverse-Z specific shadow-bias guidance: no source found. The bias-sign and ortho-depth-linearity reasoning in 3.1 is our own; validate on screenshots and with a plane test.
5. WGSL exact signatures for `textureSampleCompareLevel` and `textureGatherCompare` on `texture_depth_2d_array` were not re-read (spec fetch truncated before the built-ins). Check with naga's validation test at implementation time.
6. PCSS (S26): NOT READ, only snippets; PCSS-lite constants (6 blocker taps, 12 to 16 filter taps, clamp 1 to 12 texels) are our judgement. The sun-angular-size penumbra formula is the standard parallel-plane similar-triangles result applied to a directional source (our derivation) and should be checked against a reference render.
7. Toksvig / normal-variance-to-roughness conversion: not read; mip-generation advice in 3.5.7 is a judgement. Tokuyoshi-Kaplanyan 2019 (I3D) NOT READ (2021 JCGT version read instead).
8. Specular occlusion from bent normals/cones (GTSO) is in S25: NOT READ; belongs with the GTAO owner. Lagarde's empirical function (S8/S11) is the fallback.
9. How best to build the ambient sky cubemap directly from a sky-view LUT (Hillaire, S28) is not documented in what I read; the design in 3.6 is our synthesis from S8, S11, S17, S21. The sky owner may have a cheaper analytic route for diffuse (SH from the atmosphere model) that should replace step 5.
10. Static/dynamic shadow split for far cascades (DOOM-style cache) is described only for local lights [S15]; extending it to CSM is our judgement.
11. Golden-hour illuminance for a desert at 6 to 10 degrees sun elevation: no direct measurement source; anchors are Stockholm measurements (S11), a generic sunset value (S30), and our scaling. Treat 40k to 70k lx as an art-directable starting range, not a measured fact.
12. Bend Studio's public screen-space-shadow code and parameters were not read (zip not downloaded; slide text only). Slide images (diagrams) were not viewed.
13. Interior/exterior ambient separation (3.6.1 step 8) and zone-tagged lights (3.4.6) are our own mitigations for leaking; no source found that evaluates them.
