# Atmosphere, clouds and the desert look: external references

Scope: sky, atmosphere, aerial perspective, height/volumetric fog, volumetric clouds, night sky, sand rendering and desert atmosphere effects, sun/moon maths.
Audience: engineers implementing `passes/sky.rs`, `passes/clouds.rs`, `shaders/sky*.wgsl`, `ambient.wgsl`, `clouds.wgsl` in `kiln_render`.
Convention: every constant or formula carries a source tag `[Sn]` (index in section 1). "(our judgement)" marks our own choice, estimate or derivation. "(derived)" means we derived it from tagged sources and show the working. Nothing here was run on the target GPU: every millisecond figure is an estimate unless it carries a source tag with a platform.

---

## 1. Source index

| id | title | author / org | year | URL | type | depth (1-5) | status | what it gives us |
|---|---|---|---|---|---|---|---|---|
| S1 | A Scalable and Production Ready Sky and Atmosphere Rendering Technique | S. Hillaire, Epic | 2020 | https://sebh.github.io/publications/egsr2020.pdf | paper (EGSR) | 5 | READ fully (pdftotext) | The method: transmittance / sky-view / multi-scattering / aerial-perspective LUTs, coefficients, phase functions, perf table, limits |
| S2 | UnrealEngineSkyAtmosphere sample (RenderSkyCommon.hlsl, RenderSkyRayMarching.hlsl) | S. Hillaire | 2020 | https://github.com/sebh/UnrealEngineSkyAtmosphere (raw files under /master/Resources/) | reference code (MIT) | 5 | READ partly (via WebFetch summariser, two shader files; formulas transcribed from its output, not from raw text) | Exact LUT parameterisations, half-texel mapping, AP slice mapping, MS LUT thread layout, sun-disc test, ground bounce |
| S3 | Physically Based Sky, Atmosphere and Cloud Rendering in Frostbite (course notes) | S. Hillaire, EA/DICE | 2016 | https://media.contentapi.ea.com/content/dam/eacom/frostbite/files/s2016_pbs_frostbite_sky_clouds.pdf | course notes | 5 | READ partly (sections 2-5, appendices A, B; not the noise appendix D) | Coefficient derivation (ozone), sun illuminance/luminance/limb darkening, moon/stars numbers, cloud material, ambient, dual-lobe phase, analytic integration, temporal integration, cloud shadow map, cloud/AP interaction, perf on Xbox One |
| S4 | Physically Based and Unified Volumetric Rendering in Frostbite | S. Hillaire | 2015 | https://www.slideshare.net/DICEStudio/physically-based-and-unified-volumetric-rendering-in-frostbite | SIGGRAPH slides | 4 | READ partly (SlideShare text through a WebFetch summariser; original PDF/RAR on ea.com not fetchable: 404 for the PDF path) | Froxel volume formats, 5% EMA temporal, analytic integral, tile sizes and PS4 timings |
| S5 | Volumetric Fog: Unified compute shader based solution to atmospheric scattering | B. Wronski, Ubisoft | 2014 | https://bartwronski.files.wordpress.com/2014/08/bwronski_volumetric_fog_siggraph2014.pdf | SIGGRAPH slides (speaker notes) | 5 | READ fully (pdftotext, 67 slides) | Froxel algorithm, 160x90x64 layout, exponential depth, ESM shadow downsample, temporal jitter, 1.1 ms cost, GI/SH for ambient fog |
| S6 | The Real-time Volumetric Cloudscapes of Horizon Zero Dawn | A. Schneider, N. Vos, Guerrilla | 2015 | https://www.advances.realtimerendering.com/s2015/The%20Real-time%20Volumetric%20Cloudscapes%20of%20Horizon%20-%20Zero%20Dawn%20-%20ARTR.pdf | SIGGRAPH slides (transcript) | 5 | READ fully | Noise textures (sizes/channels), two-LOD sampler, march counts, 6-sample cone light, Beer + HG + powder, reprojection scheme, 2 ms |
| S7 | Nubis: Authoring Real-Time Volumetric Cloudscapes with the Decima Engine | A. Schneider | 2017 | https://advances.realtimerendering.com/s2017/Nubis%20-%20Authoring%20Realtime%20Volumetric%20Cloudscapes%20with%20the%20Decima%20Engine%20-%20Final%20.pdf | SIGGRAPH slides (transcript) | 4 | READ partly (density model, authoring/weather sections; skimmed rest) | Remap-based density model, coverage remap, wind skew, anvil, cloud map channels, weather-state blending |
| S8 | Nubis, Evolved | A. Schneider | 2022 | https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-NubisEvolved-NoVideos.pdf | SIGGRAPH slides | 4 | READ partly (text and shader snippets only; images not viewable) | Vertical-profile / 2.5D (cirrus) / envelope models, code snippets for density and light, step-size constants, 1.3 ms vs 4.2 ms |
| S9 | Nubis Cubed | A. Schneider | 2023 | https://advances.realtimerendering.com/s2023/Nubis%20Cubed%20(Advances%202023).pdf | SIGGRAPH slides | 2 | READ partly (skimmed; voxel clouds are out of scope) | Confirms noise 128^3 / profile formulas, voxel-cloud storage costs (why we do not use them) |
| S10 | Convincing Cloud Rendering | R. Hogfeldt, Chalmers (Frostbite) | 2016 | https://publications.lib.chalmers.se/records/fulltext/241770/241770.pdf | master's thesis | 4 | READ partly (chapters 4-7, appendix B) | Noise texture sizes/formats, 4-step exponential sun march, temporal upsampling algorithm, early exit, resource table |
| S11 | Optimisations for Real-Time Volumetric Cloudscapes | A. Toft, H. Bowles, D. Zimmermann, Studio Gobo | 2016 | https://arxiv.org/pdf/1609.05344 | short paper | 4 | READ fully | Analytic integration, 8 steps + random offset + TAA, GTX 1080 timings per variant |
| S12 | Sand Rendering in Journey | J. Edwards, thatgamecompany | 2012 | https://advances.realtimerendering.com/s2012/thatgamecompany/SandRenderingInJourney_thatgamecompany.pptx | SIGGRAPH slides + speaker notes | 5 | READ fully (slide XML text and all notes extracted) | The full list of sand tricks and the reasoning behind each, including the shipping diffuse formula |
| S13 | Journey sand shader series, parts 4-6 (Russian translation) / original | A. Zucconi (habr translation) | 2019 | https://habr.com/ru/articles/487154/ (original: https://www.alanzucconi.com/2019/10/08/journey-sand-shader-1/ ... -6/) | tutorial | 3 | READ partly (habr: parts 4-6 only). Original site NOT READ: Cloudflare challenge page returned | Ocean specular and glitter as code, ripple normal blending by steepness |
| S14 | Precomputed Atmospheric Scattering: a New Implementation (demo.cc) | E. Bruneton | 2017 | https://ebruneton.github.io/precomputed_atmospheric_scattering/atmosphere/demo/demo.cc.html | reference code | 3 | READ partly (constants only, via summariser) | Reference constants: Mie g, ground albedo 0.1, ozone profile, sun angular radius, 120 degree max sun zenith |
| S15 | General Solar Position Calculations | NOAA GML | n.d. | https://gml.noaa.gov/grad/solcalc/solareqns.PDF | equations sheet | 5 | READ fully | Equation of time, declination, hour angle, zenith, azimuth, sunrise |
| S16 | Depth-aware upsampling (INSIDE volumetric light) | M. Gjoel | n.d. | https://pixelmager.github.io/depth_aware_upsampling/upsampling | blog | 3 | READ partly (via summariser) | Stochastic depth-aware 4-tap upsample of half-res fog that TAA can accumulate; blue-noise-per-frame offset |
| S17 | Moving Frostbite to PBR (slides) | S. Lagarde, C. de Rousiers | 2014 | https://blog.selfshadow.com/publications/s2014-shading-course/frostbite/s2014_pbs_frostbite_slides.pdf | SIGGRAPH slides | 2 | READ partly (exposure and sun-lux slides; the course-notes PDF with the exposure maths was downloaded but pdftotext timed out, so section 5.1 NOT READ) | Sun > 100,000 lux, "Sunny 16" validation, saturation-based sensitivity |
| S18 | Lux (illuminance table) | Wikipedia | live | https://en.wikipedia.org/wiki/Lux | encyclopaedia (secondary) | 2 | READ | Illuminance for twilight, moon, starlight (secondary source; used for order of magnitude only) |
| S19 | Twilight | Wikipedia | live | https://en.wikipedia.org/wiki/Twilight | encyclopaedia (secondary) | 2 | READ | Civil/nautical/astronomical twilight definitions (0-6, 6-12, 12-18 degrees below horizon) |
| S20 | Sky Atmosphere component properties | Epic Games | live | https://dev.epicgames.com/documentation/en-us/unreal-engine/sky-atmosphere-component-properties-in-unreal-engine | engine docs | 3 | READ (no default values given on the page) | Which artistic knobs production uses: AP view distance scale, AP start depth 100 m, height-fog contribution, multi-scattering factor (2 for Earth when not "high quality") |
| S21 | Journey inspired sand rendering | T. Volp | 2015 | https://timvolp.blogspot.com/2015/04/journey-inspired-sand-rendering.html | blog | 2 | READ | A minimal (and non-physical) grain-specular variant; mostly a warning of what not to ship |
| S22 | HZD cloud system thread / forum notes on the Perlin-Worley remap | gamedev.net, Godot forum | n.d. | https://gamedev.net/forums/topic/680832-horizonzero-dawn-cloud-system/ | forum | 1 | search-result snippets only (NOT opened) | Claim that the working remap is `remap(perlin, -worley_fbm, 1, 0, 1)`; treat as unverified (our judgement tags it) |
| S23 | Interleaved gradient noise (constants) | Demofox blog, citing J. Jimenez (CoD:AW, 2014) | 2022 | https://blog.demofox.org/2022/01/01/interleaved-gradient-noise-a-different-kind-of-low-discrepancy-sequence/ | blog | 1 | search snippet only (NOT opened); constants not confirmed against Jimenez's slides | IGN formula constants |
| S24 | Heat haze distortion (shaderlab) | gamedev.net | n.d. | https://gamedev.net/shaderlab/38-heat-haze-distortion/ | tutorial | 1 | search snippet only (NOT opened) | Structure of a screen-space heat-haze (scrolling noise offset + mask) |

NOT READ (do not base anything on these): Bruneton and Neyret 2008 "Precomputed Atmospheric Scattering" paper (only the 2017 constants S14 were read); Preetham 1999 and Hosek-Wilkie 2012 (comparison only, via S1's description); Bauer "Creating the Atmospheric World of Red Dead Redemption 2" (SIGGRAPH 2019; only a 232 MB PPTX exists, not fetched); Zucconi original posts (blocked); Haggstrom Umea thesis (no PDF located; only a catalogue record); Olajos Lund thesis (abstract only); Lagarde and de Rousiers course-notes PDF (45 MB; text extraction timed out); Maxime Heckel's cloud article (found, not opened); Gjoel and Svendsen INSIDE slides (loopit.dk; not opened); Hoobler NVIDIA GDC 2016 volumetric light notes (found, not opened); the GPU Pro 7 chapter that has the HZD shader constants (no access). Journey GDC video not used.

Limits of what was read: S6 and S8 are slide transcripts, so the numeric height-profile curves for cumulus/stratus presets are NOT in them. Anything on cloud profile curves in section 3.3 is marked "(our judgement)" or comes from the S8 shader snippets.

---

## 2. Recommended design for Kestrel Range

### 2.1 One-page summary

Principle: one physically based atmosphere model (S1) drives everything: sky pixels, aerial perspective, sun colour, sky ambient, fog colour, cloud lighting, cirrus colour, star extinction. Time of day then costs nothing extra and lighting can never disagree with the sky. Clouds are a Nubis/HZD-style raymarched slab (S6, S8) rendered at reduced resolution with jittered marching and temporal reprojection (S3, S10, S11). Local fog is a small froxel volume (S4, S5). Sand gets Journey's perceptual tricks (S12) only where physically based shading (GGX + 3D grain normals) cannot deliver them.

Decisions, per tier. Costs are estimates for Arc 140V at 1920x1200, render_scale 1.0 unless noted (our judgement, scaled from S1/S3/S4/S11 platform numbers: GTX 1080 total sky 0.31 ms at 720p [S1]; Xbox One clouds 1.6 ms at 1080p half-res 16 samples [S3]; PS4 froxel fog 0.83 ms at 900p with 16x16 tiles [S4]).

| Component | Low | Medium (default) | High / Ultra |
|---|---|---|---|
| Transmittance LUT | 256x64 Rgba16F, rebuilt only when atmosphere params change | same | same |
| Multi-scatter LUT | 32x32 Rgba16F, same trigger | same | same |
| Sky-view LUT (sun) | 128x72, every frame | 192x108 | 192x108 |
| Sky-view LUT (moon) | only when moon above horizon and E_moon significant; else skipped | same | same |
| Aerial-perspective volume | 24x16x16, 12 samples/column | 32x32x32 | 32x32x32 with 2x samples |
| Sun disc | limb-darkened gradient, clamp | same | same |
| Sky ambient | 3 radiances (zenith, horizon, ground) via existing `Globals` fields | L2 SH (9 RGB) from sky-view LUT | L2 SH plus 16x16 mini-cube for specular |
| Height fog | analytic exponential height fog coloured from the sky-view horizon [S3] | froxel volume 80x50x48 (24 px tiles) | froxel 120x75x64 (16 px tiles) [S4] |
| Light shafts | none | from froxel (sun shadow sampled per voxel) | same plus screen-space god-ray boost near sun |
| Clouds (3D slab) | march buffer 1/4 res per axis, 20 steps, 3 light samples | 1/2 res per axis, 1 of 4 pixels per frame (checkerboard) + EMA, 32 steps, 4 light samples | 1/2 res every frame + EMA 5-10%, 40 steps, 5 light samples |
| Cirrus | 2D noise layer, single sample, in the sky composite | same, 2 octaves | same, 3 octaves + lit edges |
| Cloud shadow on terrain | 128x128 map, updated every 4th frame | 256x256, every 2nd frame | 256x256 every frame |
| Night | stars + moon disc, no moon sky-view | + moon sky-view, Milky Way band | same |
| Heat haze | off | post-TAA UV displacement, mask by distance and horizon angle | same + depth-aware rejection |
| Estimated GPU cost | about 0.9 ms | about 1.6 ms | about 2.2 ms (over budget; Ultra only) |

Medium breakdown (estimates): LUT upkeep 0.05 (T and MS amortised) + sky-view 0.08 + AP 0.05 + composite pass 0.2 + clouds 0.7 (clear-sky early-out makes the mostly-clear default cheaper than the worst case) + cloud shadow map 0.05 + froxel fog 0.35 + SH integration 0.02 = about 1.5 ms, leaving 0.5 ms of the 2.0 ms budget as margin for the overcast/stormy worst case.

Where this deviates from stock Hillaire (and why):
1. AP volume reaches 32 km, not just the basin: clouds and skyline buttes need it (S3 5.9.1), but the near field (50-700 m) is served by the separate froxel fog because Earth-like coefficients give almost no visible haze over 500 m (see 3.2). This is the single most important look decision.
2. Dust is its own medium (froxel + analytic fog), not just a big Mie coefficient, so the sky and the near haze can be tuned independently. A moderate global Mie boost (x3-x6) still warms sunsets.
3. LUTs are built for a unit sun (illuminance = 1) like the reference sample's `ILLUMINANCE_IS_ONE` mode [S2], so sun/moon colour and brightness multiply at lookup time. Changing time of day never rebuilds the expensive LUTs.
4. Sky ambient is integrated from the sky-view LUT on the GPU every frame, so ambient colour follows time of day, dust and clouds automatically. The existing hook `ambient_light` stays; only its source changes.

### 2.2 Why not alternatives

| Alternative | Why not |
|---|---|
| Analytic sky (Preetham, Hosek-Wilkie) | Ground-only, one atmosphere, no aerial perspective volume, no twilight Earth shadow, no coupling to dust/ozone [S1 section 2]. Fine as an offline cross-check only. |
| Bruneton 4D precomputed scattering | 250 ms update when parameters change [S1 section 7], LUT precision artefacts at the horizon, hard to animate dust. |
| Full-screen per-pixel raymarched sky | 32-sample sky with volumetric shadows costs about 1.0 ms on a GTX 1080 [S1 section 7]; too much for an iGPU. |
| Voxel clouds (Nubis 3) | Needs multi-hundred-MB authored volumes [S9 storage table]; Kestrel is procedural-only. |
| Shadertoy-style fBm clouds | No large-scale structure; reads as noise rather than weather [S6 slides 24-28]. |
| Radial-blur god rays only | Vanish when the sun is off-screen [S5 slide 14]; the golden-hour sun is often behind or beside the player. |

### 2.3 Environment additions needed (proposal; touches the frozen `Environment` struct, so the lighting owner must agree)

`latitude_deg`, `day_of_year`, `moon_phase` (0..1), `dust` (0..1, scales Mie and fog dust), `cloud_type` (0 stratus .. 0.5 strato-cumulus .. 1 cumulus; plus `storm` 0..1), `precipitation` (darkens clouds, S6), keep `cloud_coverage`, `wind`, `fog_density` (maps to dust extinction base), `time_of_day`. The existing `sun_dir`/`sun_illum` Globals fields are filled from the atmosphere, not authored (3.1.7).

---

## 3. Implementation briefs

### 3.1 Physically based sky and atmosphere (Hillaire 2020)

#### 3.1.1 Model and units

- Planet: sphere radii R_ground = 6360 km, R_top = 6460 km (100 km layer) [S1 section 4]. Bruneton's demo uses R_top = 6420 km [S14]; either is fine, we use S1.
- Work in kilometres inside LUT shaders (as S2 does) so coefficients are per-km: multiply the per-metre values below by 1000.
- Camera sits at `(0, R_ground + h_km, 0)`; horizontal movement is ignored (curvature only matters over tens of km). Basin 512 m wide, 55 m cliffs: h_km = 0.0017..0.06.
- f32 precision: at radius 6360 km f32 spacing is about 0.5 m, harmless for km-scale scattering, but ray-sphere intersections must use the stable form (compute `b = dot(p, d)`, `c = dot(p,p) - R*R` with p in km, avoid catastrophic cancellation in `sqrt(b*b - c)` by using `c = (|p|-R)*(|p|+R)`) (our judgement).
- Units of lighting: the LUTs hold radiance for a unit sun (E = 1, white). Real colour is `L = E_sun_rgb * LUT`. This is the `ILLUMINANCE_IS_ONE` trick of S2.

#### 3.1.2 Medium coefficients (per metre unless noted; RGB = 680, 550, 440 nm [S3 3.3])

| Component | scattering sigma_s (x1e-6 /m) | absorption sigma_a (x1e-6 /m) | density vs altitude h (km) | phase | source |
|---|---|---|---|---|---|
| Rayleigh | (5.802, 13.558, 33.1) | 0 | exp(-h/8) | (3/(16 pi))(1+cos^2 t) | [S1 Table 1, section 4] ; S3 gives (5.8, 13.5, 33.1) |
| Mie (aerosol/dust) | 3.996 (grey) | 4.40 in S1 Table 1; S3 implies 1.11 x scattering = 4.44 | exp(-h/1.2) | Cornette-Shanks, g = 0.8 default | [S1 Table 1, section 4], [S3 Table 2] |
| Ozone | 0 | (0.650, 1.881, 0.085) | tent: max(0, 1 - abs(h-25)/15), i.e. 30 km wide centred at 25 km | none (absorbs only) | [S1 Table 1, section 4] |

Notes:
- Ozone matters: without it the sunset/dusk sky turns too yellow and the zenith loses its deep blue [S3 3.4]. S3 recovered (3.426, 8.298, 0.356) x 0.06 x 1e-5 /m when forced onto the Rayleigh density profile; the S1 tent profile with (0.650, 1.881, 0.085) e-6 is the cleaner modern choice and what the reference sample uses.
- Cornette-Shanks: `p(t,g) = 3/(8 pi) * (1-g^2)/(2+g^2) * (1+cos^2 t)/(1+g^2-2 g cos t)^1.5` [S1 section 4]. Henyey-Greenstein is an acceptable cheaper substitute. Careful with the sign convention for cos t (S2 evaluates with the negated cosine of view/sun); validate by checking that the halo is brightest looking toward the sun.
- Ground: purely diffuse, albedo 0.3 in S1 (NASA Earth), 0.1 in Bruneton's demo [S14]. For a sandy desert use 0.30-0.40 (our judgement). It lifts and warms the lower sky and the multi-scattering term.
- Ground bounce in S2: `L += E * T_sun(ground) * throughput * N.L * albedo / pi` added when the ray ends on the planet.
- Zenith sanity numbers for unit tests: S3 reports sun transmittance at zenith (0.925, 0.861, 0.755) and at the horizon (0.0499, 0.004, 4.1e-5) for its default Earth. Our own check of S1 coefficients (derived): vertical optical depth Rayleigh (0.0464, 0.1085, 0.2648) + ozone integral 15 km x sigma_oa = (0.0098, 0.0282, 0.0013) + Mie extinction 8.4e-6 x 1200 m = 0.0101 gives T_zenith = (0.936, 0.863, 0.759), which agrees with S3 to about 1%. Use these as CPU unit-test targets (tolerance 3%).

#### 3.1.3 LUTs: sizes, formats, parameterisations

Formats: all `Rgba16Float` (filterable, valid as write-only `texture_storage_*<rgba16float, write>` in WGSL). S1 notes 16-bit float is enough for the multi-scatter LUT [S1 section 6].

| LUT | size | channels | depends on | update |
|---|---|---|---|---|
| Transmittance | 256 x 64 (2D) [S1 Table 2, 40 steps] | rgb transmittance from point to top of atmosphere (a unused) | atmosphere params only | when params change (amortise, 3.1.8) |
| Multi-scattering | 32 x 32 (2D) [S1 Table 2, 20 steps/dir, 64 dirs] | rgb Psi_ms (unit sr^-1) | atmosphere params + ground albedo | same trigger |
| Sky-view | 192 x 108 (2D) [S2]; S1 lists 200 x 100, 30 steps | rgb in-scattered radiance (for unit sun), a = 1 | camera height, sun direction | every frame |
| Aerial perspective | 32 x 32 x 32 [S1 5.4; S1 uses 32 slices over 32 km] | rgb in-scatter, a = 1 - mean(RGB transmittance) [S1 5.4, S2] | camera, sun | every frame |

Slot mapping for the existing bindings (our judgement): `sky_lut_a` = sky-view for the sun; `sky_lut_b` = sky-view for the moon (black when moon is down); `aerial_lut` = AP volume. The transmittance and multi-scatter LUTs are private to the sky pass (group 3) because only the sky compute passes and the sun-colour code read them; the forward shader needs sun colour via `Globals.sun_illum` and AP via `aerial_lut`.

**Transmittance parameterisation** (from S2, Bruneton-style): with `H = sqrt(Rtop^2 - Rbot^2)`, `rho = H * uv.y`, `r = sqrt(rho^2 + Rbot^2)`, `d_min = Rtop - r`, `d_max = rho + H`, `d = d_min + uv.x*(d_max - d_min)`, `mu = (d == 0) ? 1 : clamp((H^2 - rho^2 - d^2)/(2 r d), -1, 1)` [S2]. Inverse (derived from the forward mapping; matches Bruneton's convention): `rho = sqrt(r^2 - Rbot^2)`, `disc = r^2 mu^2 - r^2 + Rtop^2`, `d = max(0, -r mu + sqrt(disc))`, `uv.x = (d - d_min)/(d_max - d_min)`, `uv.y = rho/H`. The transmittance LUT must be fetched with half-texel clamping (below).

**Half-texel mapping.** S2 uses `fromUnitToSubUvs(u,N) = (u + 0.5/N) * (N/(N+1))` and `fromSubUvsToUnit(u,N) = (u - 0.5/N) * (N/(N-1))` [S2]; these two are not exact inverses of each other. Use the exact pair instead (our judgement): `uv = (u*(N-1) + 0.5)/N` and `u = (uv*N - 0.5)/(N-1)`, and use it consistently for encode and decode of every LUT.

**Sky-view parameterisation** [S1 5.3, S2]. Let `r = |camera|`, `Vhorizon = sqrt(r^2 - Rbot^2)`, `Beta = acos(Vhorizon/r)`, `ZenithHorizonAngle = pi - Beta`. Texture is oriented to the camera's local up, so the horizon is a horizontal line; no sun disc inside it.
- Decode (texel uv to view direction), after converting uv with the sub-uv mapping:
  - if `uv.y < 0.5` (sky half): `c = 1 - 2*uv.y; c = 1 - c*c; cosZenith = cos(ZenithHorizonAngle * c)`
  - else (ground half): `c = (2*uv.y - 1)^2; cosZenith = cos(ZenithHorizonAngle + Beta*c)`
  - `c = uv.x^2; lightViewCos = -(2c - 1)`
  Here `lightViewCos` is the cosine of the azimuth between the sun and the view direction, both projected onto the horizon plane.
- Encode (view direction to uv): sky half `c = 1 - acos(cosZenith)/ZenithHorizonAngle; c = sqrt(c); c = 1 - c; uv.y = 0.5*c`; ground half `c = sqrt((acos(cosZenith) - ZenithHorizonAngle)/Beta); uv.y = 0.5*c + 0.5`; `uv.x = sqrt(0.5 - 0.5*lightViewCos)`.
- Effect: the quadratic latitude mapping packs texels toward the horizon, where the visual frequency is highest [S1 Fig 5]. Because Kestrel's camera is within 60 m of the ground, `Beta` is about pi/2 and the horizon is at 90 degrees zenith; for sky pixels only the top half is sampled (terrain covers the rest). Option for Low tier: 192 x 64 with the lower half clamped (our judgement).
- Sun disc is NOT part of the LUT; composite it afterwards [S1 5.3].
- At each texel: march from camera to atmosphere top (or ground) with 30 steps and a t^2-like sample distribution (`t0 = tMax (s/N)^2`, `t1 = tMax((s+1)/N)^2`, sample at `t0 + 0.3(t1-t0)`) [S2], with analytic segment integration `L += throughput * (S - S*exp(-sigma_t dt))/sigma_t`, `throughput *= exp(-sigma_t dt)` [S2, S3 eq 17]. Single-scatter term per step: `S = E*(earthShadow * T_sun(P) * phase + Psi_ms(P)*sigma_s)` where `phase = sigma_s_mie*CS(g,cos) + sigma_s_ray*Rayleigh(cos)` [S2 `MieRayPhase = true`], `T_sun` from the transmittance LUT at height(P) and sun zenith at P, `earthShadow = 0` if the ray from P toward the sun hits the planet [S2].

**Multi-scattering LUT** [S1 5.5, S2]. uv: `u = 0.5 + 0.5*cos(theta_sun)`, `v = (h)/(Rtop - Rground)` (sample altitude), half-texel mapped [S1 5.5.2, S2].
- Per texel: dispatch a workgroup of 64 threads (one per direction), 8 x 8 stratified over the sphere: `theta = 2 pi (i+0.5)/8`, `phi = acos(1 - 2 (j+0.5)/8)`; per direction ray-march 20 steps with an isotropic phase (1/(4 pi)), ground enabled, no Mie/Rayleigh phase [S2].
- Per direction accumulate two numbers: `L` (second-order scattered luminance for unit sun) and `MultiScatAs1` (the transfer factor of integrating `sigma_s * T` with unit radiance). Scale each by `4 pi / 64`, reduce over the 64 threads in `var<workgroup>`; then `f_ms = sum(MultiScatAs1)/(4 pi)`, `L2 = sum(L)/(4 pi)`, and `Psi_ms = L2 / (1 - f_ms)` [S1 eq 9-10, S2]. Output `Psi_ms * MultipleScatteringFactor` (the factor is an artist scalar, default 1; Epic's docs mention 2 as a better Earth match in some modes [S20]).
- Assumptions to remember (limits): order >= 2 is isotropic; visibility ignored; accuracy drops for very dense atmospheres or strong forward Mie g (RMSE 0.0058 at g=0 vs 0.039 at g=0.8 for Mie-only) [S1 section 6, Fig 12]. A dusty desert sky with high Mie is exactly where this degrades gently: expect slightly the wrong hue, not an explosion (energy conserving) [S1 section 8].

**Aerial-perspective volume** [S1 5.4, S2].
- Frustum-fitted 3D texture: x,y = screen uv, z = depth slice. Store in-scatter RGB and in alpha `1 - mean(T_rgb)` (mean of the three channel transmittances) [S1, S2]. Apply as `colour = colour * (1 - a) + rgb`; this is "a" meaning opacity.
- Depth distribution [S2]: 32 slices, squared distribution `slice_depth = Dmax * ((k+0.5)/32)^2`; lookup `w = sqrt(depth/Dmax)`; for `slice < 0.5` weight `saturate(slice*2)` fades the first slice from zero to avoid a visible shell at the camera. S2 uses 4 km per slice (S1 quotes 32 km range); we recommend `Dmax = 32 km` (our judgement) so clouds (3.3.9) and far buttes are covered. Slice thickness: first slice about 31 m, slice 4 at about 500 m.
- Build with one thread per (x,y) column marching through all slices incrementally with 2 sub-steps per slice and accumulating (our judgement; S2 re-marches from the camera per slice at `(slice+1)*2` steps, which is correct but wastes about 16x ALU; both give the same result).
- Application: at each opaque pixel, `view_depth` from the reverse-Z depth: with an infinite reverse-Z projection `view_z = near / depth` (our derivation; `near` is `Globals.camera_pos.w`), then `w = sqrt(view_z_dist / Dmax)` using distance along the ray, not z.

#### 3.1.4 Sun disc with limb darkening

- Angular diameter 0.527 to 0.545 degrees [S3 4.1]; S2 uses a 0.505 degree disc test (`cos(0.5*0.505 deg)`), Bruneton 0.00935 rad (0.536 deg) [S14]. Use 0.545 degree (solid angle 7.11e-5 sr [S3]) for the physical value, but for the screen you may enlarge it moderately for readability; the luminance auto-dims when you enlarge it if you derive radiance from illuminance as below [S3 4.1.2].
- Radiance from illuminance [S3 4.1.2, eq 14-16]: `omega = 2 pi (1 - cos(theta/2))`, `L_zenith = E_zenith/omega`. Example: E = 120,000 lux -> L = 1.69e9 cd/m^2 [S3].
- Authoring convention (ours): author the top-of-atmosphere sun illuminance `E_toa` (white), not the ground value. Our recommendation `E_toa = 126,000 lux` (our judgement: gives roughly 108,000 lux perpendicular at zenith after the 0.86 mean transmittance, inside the 100,000-120,000 range of S3 4.1.1 and above S17's measured "above 100,000"). The ground illuminance then follows from `T_sun` and changes colour with elevation. (S3 instead authors the zenith ground value and divides by the zenith transmittance to recover an outer-space value, which tints it; we avoid that.)
- Sun colour at a point for lighting: `E_sun_rgb = E_toa * T_LUT(h_camera, mu_sun)`. At the horizon use `max(mu_sun, small negative)`; with the sun below horizon the LUT value goes to zero smoothly.
- Disc pixel radiance: `L = (E_toa/omega) * T_LUT(...) * limb(r)` where r in [0,1] is distance from the disc centre over its radius.
- Limb darkening [S3 appendix B, Neckel model; HLSL listing; variable naming in the listing is ambiguous, restated here with r = 0 at the centre]: `mu = sqrt(1 - r^2)`; `factor_rgb = 1 - u*(1 - mu^a)` with `u = 1` and `a = (0.397, 0.503, 0.652)` for RGB (680, 550, 440 nm) [S3]. Alternative fifth-order polynomial in mu [S3, Hestroffer-Magnan]: `f = a0 + a1 mu + a2 mu^2 + a3 mu^3 + a4 mu^4 + a5 mu^5` with per-channel coefficients a0 = (0.34685, 0.26073, 0.15248), a1 = (1.37539, 1.27428, 1.38517), a2 = (-2.04425, -1.30352, -1.49615), a3 = (2.70493, 1.47085, 1.99886), a4 = (-1.94290, -0.96618, -1.48155), a5 = (0.55999, 0.26384, 0.44119) [S3 listing 7].
- Energy normalisation (derived): the disc's mean factor for the Neckel form is `2/(a+2)` = (0.835, 0.798, 0.754); divide `factor` by that so the disc still integrates to the authored illuminance. The limb gradient makes the centre brighter by about 1.2x and the edge darker, a subtle reddened rim that reads as "real sun" at sunset (S3 Fig 24).
- Visibility: the sun disc is added only where the pixel is sky (depth == 0) and the ray does not hit the planet [S2 `GetSunLuminance`]; terrain and clouds occlude naturally because clouds composite over it with alpha.
- fp16 overflow pitfall (important, our judgement): 1.7e9 cd/m^2 overflows `Rgba16Float` (max 65504). Either (a) write pre-exposed values (multiply by the exposure scale held in `Globals.sun_illum.w`) or (b) clamp each channel to about 3.0e4 before writing and add a separate bloom-friendly halo. TAA neighbourhood clamp and bloom also break if one pixel is 1e4 times the neighbours; clamp the disc to about 100x the brightest sunlit sand (a soft cap, e.g. `L = cap * (1 - exp(-L/cap))`).

#### 3.1.5 Deriving sun illuminance and sky ambient from the same model

1. **Sun illuminance** (per frame): `E_sun_rgb = E_toa * T(h_cam, mu_sun)` evaluated on the CPU with a straight Rust port of the transmittance integral (40 steps; microseconds) so that `Globals.sun_illum` can be filled before the GPU runs (our judgement; avoids GPU->CPU readback). Multiply by the cloud transmittance toward the sun (3.3.8) on the GPU where needed, not on the CPU. Use the same code for the unit tests in 3.1.2.
2. **Moon illuminance**: `E_moon = 0.26 lux` at full moon, angular diameter 0.568 degrees (solid angle 7.11e-5 sr as quoted, which is the same figure S3 prints for the sun), luminance 3658 cd/m^2 [S3 4.2]; scale by phase (our judgement: `E = 0.26 * phase_illum * T_moon`).
3. **Sky ambient** (GPU compute, 1 workgroup of 64 or 256 threads, every frame):
   - Sample the sun sky-view LUT (and the moon one) at N = 16 x 8 directions over the upper hemisphere with the cosine-weighted solid-angle weight `w = sin(theta)*dtheta*dphi`; accumulate L2 SH (9 coefficients per RGB): basis constants `Y00 = 0.282095`, `Y1x = 0.488603`, `Y20 = 1.092548 xy`, `0.315392 (3z^2-1)`, `0.546274 (x^2-y^2)` (standard SH, not from the S sources). Convolve with the cosine lobe `A0 = pi, A1 = 2pi/3, A2 = pi/4` to get irradiance (standard).
   - Because the sky-view lower half is a flat grey ground, do NOT use it for ambient; instead add the ground term analytically: `L_ground = albedo * (E_sun_rgb*max(mu_sun,0) + E_sky_horizontal)/pi`, injected into the SH as a lower-hemisphere constant (our judgement). Use the real sand albedo here (about 0.35).
   - Output: a 9 x vec4 storage buffer `SkyLighting` plus `sky_zenith`, `sky_horizon`, `ground_ambient` radiances (what the old hemisphere `ambient_light` consumes). Binding it needs one new binding in group 1 (a read-only storage buffer; there are only 4 storage buffers in groups 0-1 so the default 8-per-stage limit is safe). If the lighting owner refuses new bindings, fall back to writing the three existing `Globals` radiances from a 1-frame-late tiny readback (our judgement: avoid, introduces stalls).
   - Cloud and dust correction: multiply sky ambient by `1 - 0.6 * overhead_cloud_coverage` and tint toward grey (our judgement), and add cloud-scattered light by reading the low-res cloud buffer's mean (S3 5.9.2 shows the principle: thick cloud blocks scattered sun light and adds its own light).
4. **Specular ambient**: for glossy parts of sand/rock/weapon, `sky_radiance(reflect_dir)` samples the sky-view LUT at the exact direction (one texture fetch) for roughness < 0.4, and the SH for rougher surfaces. No cubemap needed (our judgement). The hook `sun_disc(dir)` returns the limb-darkened disc radiance for specular glints on metal.
5. **Consistency rule**: sun colour, sky ambient and the sky-view LUT are all multiplied by the same exposure scale (`Globals.sun_illum.w`) when written; never mix pre-exposed and un-exposed values.

#### 3.1.6 Earth-like vs artistic tweaks for a dusty desert

Everything is our judgement except where tagged; each tweak should be exposed as a single `dust` slider and a handful of presets.

| Parameter | Earth default | Desert golden-hour suggestion | Effect |
|---|---|---|---|
| Mie scattering sigma_s (x1e-6 /m) | 3.996 [S1] | x3 to x8 (12 to 32) | stronger forward halo around the sun, whiter/yellower horizon, lower contrast at distance |
| Mie absorption | 4.40 [S1] | keep ratio (absorption/scatter about 1.1) | desert dust is slightly absorbing (iron oxides) so sunset stays warm, not milky |
| Mie g | 0.8 [S1, S14] | 0.65 to 0.75 | wider halo; real dust is less sharply forward-peaked than haze |
| Mie scale height | 1.2 km [S1] | 2 to 3 km | convective desert boundary layer lofts dust higher |
| Rayleigh | as table | unchanged | |
| Ozone | as table | keep | needed for blue-violet zenith at dusk [S3 3.4] |
| Ground albedo | 0.3 [S1] | 0.30 to 0.40 | warms and lifts the lower sky |
| Multi-scatter factor | 1 | 1 | |
| Sun E_toa | | 126,000 lux (3.1.4) | |
| AP view-distance scale | | 1 to 4, on top of the real Mie (like Epic's knob [S20]) | optional "thicker" far haze without touching sun colour |

Reality check (derived): extinction visibility `V = 3.9/sigma_ext`. Earth-default Mie ext 8.4e-6 /m (plus Rayleigh) gives hundreds of km, i.e. practically no haze over the 500 m basin; a desert day with 20 km visibility corresponds to ext about 2e-4 /m (about 24x default). That much Mie everywhere would also darken and redden the sun far too much (vertical Mie optical depth 0.24 -> at 10 degrees elevation (air mass about 5.6) tau = 1.4 -> sun transmittance 0.25 grey). So: scale Mie 3-8x globally (visible halo, warm sunset) and put the extra near-ground haze into the separate dust fog layer (3.2.3). Do not try to get near-field haze purely from the atmosphere LUT.

Sun colour check (derived, flat-slab air mass `AM = 1/(sin(h) + 0.50572 (h + 6.07995)^-1.6364)`, h in degrees; this is the Kasten-Young fit from memory, not from our sources, verify): at 10 degrees AM = 5.6 -> optical depth (R,G,B) = AM x (0.066, 0.147, 0.276) -> T = (0.69, 0.44, 0.21) -> after normalising to G, (1.57, 1, 0.48) which is about 3800 K via McCamy's formula. At 5 degrees AM = 10.3 -> T = (0.51, 0.22, 0.058) -> about 2800 K. These are the colours the model should reproduce; if the sun at 10 degrees looks white-yellow, extinction is wrong.

#### 3.1.7 Time-of-day drive (summary; full maths in 3.6)

`sun_dir` and `moon_dir` come from 3.6, then `Globals.sun_dir`, `sun_illum` (3.1.5 step 1) and `time` are filled. Transmittance and MS LUTs are untouched by sun movement; sky-view and AP rebuild every frame.

#### 3.1.8 Update cost and amortisation

- GTX 1080 per-pass timings [S1 Table 2]: transmittance 0.01 ms, sky-view 0.05 ms, AP 0.04 ms, multi-scatter 0.07 ms; total 0.31 ms including composite at 720p. iPhone 6s: transmittance 0.53 ms, sky-view 0.27 ms (96x50, 8 steps), AP 0.11 ms (32x32x16, 8 steps), MS 0.12 ms [S1]. Frostbite on Xbox One: 720p sky 0.42 ms, AP 32x32x16 0.05 ms, full LUT rebuild 3.5 ms or 0.22 ms/frame when spread over 19 frames with lerp between the last two results [S3 Table 3].
- Arc 140V estimate (our judgement): Medium LUT set about 0.15-0.25 ms if everything is rebuilt each frame; T and MS are about 60% of that and only change with dust/weather, so rebuild them over 8 frames when `dust` or ground albedo changes (lerp between two copies: 2 x 135 KB). Sky-view + AP each frame about 0.1 ms.
- When the player scrubs time of day only the sun direction changes, so cost stays flat.
- Order within `sky.update_luts` (step 6 of the frame): `T (if dirty) -> MS (if dirty) -> sky-view(sun) -> sky-view(moon, if needed) -> AP -> sky ambient SH`. Each is a compute dispatch; wrap in one timer scope.

#### 3.1.9 WGSL / wgpu notes

- Compute workgroups: T: 8x8 over 256x64; sky-view 8x8; AP 8x8 over 32x32 columns; MS: `@workgroup_size(1,1,64)` with `var<workgroup> partial: array<vec3f, 64>`; reduction with `workgroupBarrier()` in uniform control flow (no early `return` before the barrier).
- Storage textures: `texture_storage_2d<rgba16float, write>` and `texture_storage_3d<rgba16float, write>` need a matching `StorageTextureAccess::WriteOnly` layout entry and `TextureUsages::STORAGE_BINDING | TEXTURE_BINDING`. Reading the LUT in the same pass that writes it is not possible; the next pass samples it as `texture_2d<f32>` with a linear clamp sampler.
- In compute (non-fragment) code use `textureSampleLevel`; in fragment code inside loops or non-uniform branches also use `textureSampleLevel` (implicit-derivative `textureSample` is invalid there).
- Add each new shader to `shader::FILES`/`VARIANTS` so the naga test validates it without a GPU (per README).
- Avoid f16 arithmetic (optional SHADER_F16 feature); keep fp16 for storage only.
- `GlobalsGpu` is frozen at 928 B; the atmosphere pass gets its own uniform (planet radii, coefficients, scale factors, sun/moon dirs and E) in its private bind group.
- Reverse-Z: sky pixels are `depth == 0`; test with `<= 0.0` in the shader (exact 0 is stored for infinity with an infinite far plane).

#### 3.1.10 Pitfalls and how to recognise them

| Artefact | Cause | Fix |
|---|---|---|
| Hard line / banding at the horizon | linear latitude mapping or missing half-texel offsets | use the non-linear mapping and exact half-texel mapping (3.1.3) |
| Bright ring or seam where AP meets sky at the horizon | AP volume range too short, or sky pixels sampling AP | sky pixels use only the sky-view LUT; AP only where depth != 0 |
| Sky too green/yellow at sunset | ozone missing [S3 3.4] | add ozone tent absorption |
| Everything too dark at golden hour | MS LUT missing or `f_ms` clamped | check `Psi_ms`; at 10 degrees the MS term is a large fraction of zenith light |
| Sun disc flickers white blobs in TAA/bloom | fp16 overflow or 1e9 vs neighbours | clamp (3.1.4) |
| Banding in the dark sky at night | fp16 subnormal values when not pre-exposed | pre-exposure (3.4.5) |
| Shadow of the Earth missing at dusk (no purple belt, no dark band) | using a 3D LUT without azimuth (Frostbite 2016 style) | S1's sky-view keeps the azimuth axis; Earth shadow is the `earthShadow` factor in the march |
| Sun tint wrong | evaluating T for the camera ray instead of sun ray | T from LUT at (camera height, mu_sun) |

#### 3.1.11 Validation checklist (screenshots, `--capture ... --time-of-day`)

At 36 degrees north, near the equinox (mapping in 3.6.3), hours below are local solar time.
1. **Sun elevation 60 degrees (about 14:00)**: zenith deep saturated blue, horizon paler, sun disc near white, halo soft; sand reads warm-neutral; shadow side noticeably bluer than lit side; sun:sky ratio on horizontal sand about 5:1 (S17: sun about 100,000 vs sky about 20,000 lux for Sunny-16). Far mesas show a light blue-grey haze increasing with distance.
2. **10 degrees (about 17:10)**: sun orange (about 3800 K per 3.1.6), long soft shadows, horizon on the sun side yellow-orange, opposite horizon pink-lavender, zenith still blue; mesa faces lit orange, shaded faces deep blue-violet; AP visibly warms distant buttes toward sun-colour and cools them away from the sun.
3. **0 degrees (about 18:00)**: sun disc deep red-orange and dim (T about (0.05, 0.004, 4e-5) [S3]), strong orange band on the sun side up to about 10-15 degrees of the horizon, purple/blue shadow band on the opposite side (Earth shadow), ambient dropped about 10x vs 10 degrees.
4. **-6 degrees (about 18:30, civil twilight end [S19])**: sun gone; faint orange glow on the horizon at the sun azimuth fading upward into deep blue; opposite sky dark blue-violet; first bright stars at the zenith; ground nearly monochrome blue-grey but still readable.
5. **-12 degrees (nautical) and -18 degrees (astronomical)**: sky almost black except a thin horizon glow at -12; at -18 only starlight/moon.
6. Invariants (CPU tests): `T(0,mu=1)` within 3% of (0.936, 0.863, 0.759) for default coefficients (3.1.2); `f_ms < 1` everywhere in the MS LUT; sky-view at zenith with the sun at zenith is within 5% of a 200-step reference march.
7. Continuity: scrub time continuously 12:00 to 20:00 in a capture sequence; no luminance or hue jumps greater than 10% between 1-minute steps (catches LUT lerp mistakes).

---

### 3.2 Aerial perspective, height fog, volumetric fog and light shafts

#### 3.2.1 Apply in the fragment shader or as a composite?

| Approach | Pros | Cons | Verdict |
|---|---|---|---|
| In the forward fragment shader (sample AP volume + fog volume per fragment) | no extra pass; transparents use the same code [S3: Frostbite applies per-vertex on transparents; S5: forward application is "a simple look-up and FMA"] | depth is already prepassed (depth-equal) so no overdraw; but it ties fog code into every material shader and cannot fog the sky | good for transparents/particles/decals (they sample the volumes themselves) |
| Post composite after opaque forward (`sky.record`, step 8) reading depth | one fullscreen pass; handles opaque + sky; trivial to disable per quality; matches the frame order in ARCHITECTURE.md | one extra read of depth + 2 volume fetches per pixel; TAA must run after | **recommended for opaque and sky** |

Our judgement: composite with blending instead of copy: one triangle, blend state `src: One, dst: SrcAlpha` so that `out = L_scatter + dst*T` (`T` in the output alpha). Sky pixels write with `T = 0` (replace). Cost at 1920x1200: about 0.15-0.25 ms (bandwidth: depth read 9 MB + hdr read-modify-write 37 MB per frame, small compared with the shared-memory bandwidth but not nothing on an iGPU).

Apply fog/AP before TAA so history includes it, and use the same jittered depth as the forward pass so edges match.

#### 3.2.2 Aerial perspective for opaque and sky

1. Sky pixel (`depth == 0`): `L = sky_view_lookup(dir) + sun_disc(dir)` then cirrus and clouds composite over it.
2. Opaque pixel: `L_scene = L_scene*(1 - ap.a) + ap.rgb` with `ap = textureSampleLevel(aerial_lut, lin, vec3(uv, w), 0)`, `w = sqrt(dist/Dmax)`; multiply `ap.rgb` by sun-colour exposure (LUT holds unit sun) [S1, S2].
3. Optional artistic range scale: `dist' = dist * aerial_scale` before computing `w` (Epic's "AP view distance scale" [S20]); and a start depth (Epic default 100 m) to skip near work [S20].
4. Height fog colour consistency [S3 3.5]: take the sky-view value at the horizon (averaged over azimuth) as the "ambient colour" of the fog, apply the sun phase per pixel, so the fog blends seamlessly into the horizon sky.

#### 3.2.3 Near-field dust haze: analytic layer plus froxel volume

Analytic (Low tier, and the base of the froxel density):
- Extinction `sigma(h) = sigma0 * exp(-(h - h_ground)/H_dust)`, with sigma0 = `Environment.fog_density` (1/m), typical 1e-4 to 6e-4 for hazy desert, `H_dust` 150-400 m (our judgement).
- Exact integral along a ray from camera height `y0` to `y1` over length `d` with `sigma = s0 exp(-k y)`: `tau = s0*d * (exp(-k y0) - exp(-k y1)) / (k (y1 - y0))`, and the horizontal case `tau = s0 d exp(-k y0)`. Transmittance `T = exp(-tau)`; in-scatter, simplest consistent choice (our judgement): `L = (1 - T)*albedo*(sun_term + sky_horizon_radiance)` with `sun_term = E_sun_rgb*sun_vis*HG(g=0.6, cos(view, sun))` (HG carries 1/sr so the product is radiance), `albedo` about 0.9, `sky_horizon_radiance` from the sky-view LUT at the horizon (3.2.2 step 4).

Froxel volume (Medium/High; S5, S4):
- Grid aligned to the camera frustum, one cell per `tile` pixels in x,y; exponential depth distribution concentrated near the camera [S5 slide 25]: `z(k) = near * (far/near)^((k+0.5)/N)` with near = 1 m, far = 800 m (our judgement; the basin is 512 m across; beyond far, AP takes over).
- Sizes: Medium 80 x 50 x 48 (24 px tiles), High 120 x 75 x 64 (16 px tiles). Reference points: Wronski used 160x90x64 or x128 [S5] giving about 1.1 ms (2x resolution 1.6 ms) on a 2014 console; Frostbite 8x8 tiles 2.95 ms vs 16x16 tiles 0.83 ms on PS4 at 900p including point lights [S4]. We have no local lights in fog, so Medium on Arc 140V is estimated 0.3-0.4 ms (our judgement).
- Formats: scatter+extinction `Rgba16Float` 3D (rgb = scattered radiance * sigma_s, a = sigma_t), then accumulated volume `Rgba16Float` (rgb = integrated in-scatter, a = transmittance) [S4 formats: V-buffer RGBA16F; S5].
- Pass 1, injection (compute, one thread per voxel): world position of the voxel centre with temporal jitter (3D Halton per frame, same offset for the whole column [S4]); density = `sigma0*exp(-h/H_dust)*(1 + 0.5*noise(p*0.01 + wind*time))` plus dust-devil/gust volumes; scattering = albedo*extinction (albedo about 0.9); in-scatter = `sigma_s*(E_sun_rgb*sun_vis*HG(g,cos) + sky_irradiance_SH(phase-integrated))` [S4: sun from cascaded shadow maps, ambient from an SH probe integrated against the phase, S5 slides 51-54]. `sun_vis` = 1 tap of the sun shadow cascade (jitter + temporal filtering instead of a wide PCF kernel; S5 slide 58) times cloud shadow transmittance.
- Pass 2, accumulation (compute, one thread per (x,y) column marching through z): per slice use the analytic integral [S3 eq 17, S4]: `S_int = (S - S*exp(-sigma_t*dz))/sigma_t`, `L_acc += T_acc*S_int; T_acc *= exp(-sigma_t*dz)` with `sigma_t` clamped >= 1e-7 (S3 listing). Write both to the accumulated volume.
- Temporal: reproject the previous frame's pass-1 result (history) by the voxel's world position into the old camera's froxel space; blend `new*0.05 + old*0.95` (S4 uses 5% current; S10 5% for clouds); out-of-frustum -> take current only. With a fast-moving FPS camera raise alpha to 0.2-0.3 on large camera deltas (our judgement) to avoid trails; neighbourhood clamp of the history to the 3x3x3 min/max of current is optional.
- Dispatch: pass 1 `@workgroup_size(8,8,4)`, pass 2 `@workgroup_size(8,8,1)`.
- Application: `sample(volume, vec3(uv, slice_w))` with trilinear filtering; `colour = colour*T + L`. Depth to slice: `w = log(z/near)/log(far/near)`. For distances beyond `far`, extend by AP.
- Do not double count: atmosphere Mie scale (visible sky haze) and the dust layer (near haze) are separate media; the froxel result multiplies the AP result for pixels within `far` (AP from the camera to the pixel is already inside `ap`, so apply AP first on the object colour, then the froxel for the same segment; their media are different so the multiplication is valid; the energy error is second-order) (our judgement).

#### 3.2.4 Cheap light shafts

Order of preference for about 1 ms total:
1. **From the froxel volume** (above): free once the sun shadow is sampled per voxel; handles being off-screen from the sun and works with any camera direction; mesa shadows fall into the dust automatically (this is the Wronski/Hillaire point [S5 slide 17]).
2. **Screen-space ray march** (when no froxel): per pixel 8-12 steps toward the sun's screen position or along the view ray sampling the sun shadow cascade, at half resolution with IGN jitter (3.5.2), then depth-aware stochastic upsample so TAA can accumulate [S16]: four taps in a disc of radius 3.1 half-res texels, weight `1/(|d - d_bg| + 1e-5)` on edges, mean on flat regions (edge test `(max-min)/avg < 0.1`) [S16]. Cost estimate about 0.3 ms (our judgement).
3. **Radial blur from the sun** (cheapest): disappears when the sun is off-screen [S5 slide 14]; use only as a boost layer near the sun.
Avoid Hillaire's full volumetric shadowed atmosphere march (32 samples + CSM = 1.0 ms on GTX 1080 [S1 section 7]).

#### 3.2.5 Pitfalls

| Artefact | Cause | Fix |
|---|---|---|
| Flicker / swimming fog when strafing | unjittered froxels, volume aliasing | jitter per frame + EMA [S5, S4]; 1 sample/voxel is enough |
| Dark halos around the player gun/edges | low-res fog upsample bleeding | with 3D froxels no bilateral needed [S5 slide 28]; for screen-space shafts use S16 |
| Fog too thin in the basin | Earth-default coefficients | dust layer 3.2.3 and 3.1.6 reality check |
| Banding in thick haze | fp16 fine; 8-bit blend target | keep fog in HDR before tonemap; add 1/255 noise at the end of tonemap |
| Fog in shadows is black | no ambient in-scatter [S5 slide 52] | add SH ambient to injection |
| Fog brighter than sky at horizon | independent fog colour | fog ambient from the sky-view horizon (3.2.2 step 4) |

#### 3.2.6 Validation

- Look along a mesa wall at 10 degrees sun: visible warm bright shafts in dust where cliffs shadow the sun, strongest looking toward the sun.
- A 500 m object looks about 10-30% hazier than a 50 m one; a 3 km butte about 60-85% (our judgement), colour shifts toward the horizon sky colour.
- Camera step 0.5 m/frame sideways: no crawling.
- Disable fog_quality: ensure analytic fallback still matches within 20% average colour.

---

### 3.3 Volumetric clouds

#### 3.3.1 Cloud regime for the desert

- Default: mostly clear, a few cumulus (fair-weather cumulus / congestus) and high cirrus. Stormy option: cumulonimbus with anvil and dust haze.
- Geometry (our judgement): cumulus slab from `h0 = 2500 m` to `h1 = 4200 m` above ground (desert cloud bases are high); cirrus plane at 9 km; both on spherical shells of the planet (ray-sphere intersection) so they dip toward the horizon [S6 slides 70-73; S8 gives 1500-4000 m for low and 8000 m for cirrus]. Draw distance cap about 40 km (HZD used 35 km [S6]).
- Scale: with the basin only 512 m wide and mesas on the skyline, the player sees maybe 60% of the sky dome; most clouds are seen at 5-30 degrees above the cliff line. Reserve the quality budget for elevations 3-40 degrees.

#### 3.3.2 Noise textures (generated at startup, in code)

Sizes and channels from sources:
- HZD: 3D shape texture 128^3 RGBA (R = Perlin-Worley, GBA = Worley at increasing frequencies); 3D detail texture 32^3 RGB (Worley at increasing frequencies); 2D curl noise 128^2 RGB [S6 slides 30-33]. Frostbite uses a single-channel pre-composited 3D shape texture ("faster thanks to the reduction in memory bandwidth, same visual result") [S3 5.4]; S10: shape 128x32x128 RGBA8 2.1 MB, detail 32^3 RGB8 0.1 MB, weather 1024^2 RGB8 3.1 MB. Nubis uses a 128^3 4-channel composite (4.194 MB) mixing wispy and billowy by a `detail_type` [S8, S9].
- Our choice (our judgement): shape `128^3` `Rgba8Unorm` (8 MB) with channels R = Perlin-Worley, G/B/A = three Worley fBM octaves (as S6), detail `32^3` `Rgba8Unorm` (128 KB, three Worley octaves + 1 spare), curl `128^2` `Rg8Unorm`, weather map `256^2` `Rgba8Unorm`. Alternatively one pre-composited channel (S3) if memory/bandwidth matters; measure. Do not assume `R8Unorm` works as a storage format in wgpu 31 compute (WebGPU core restricts storage-texture formats; verify via `adapter.get_texture_format_features`; this was not verified).
- Tiling: all noises must wrap. Periodic Worley: for lattice frequency `f`, feature points in cell `c` are hashed from `c mod f`; periodic Perlin: gradient hash on `c mod f`. 3D generation: one compute pass per texture, `@workgroup_size(4,4,4)`, 128^3 = 2.1M threads (about 27 neighbour cells x 3 octaves for Worley, 4-5 Perlin octaves); startup GPU time about 20-60 ms on an iGPU (our judgement).
- Recipes:
  - Worley fBM channel `wN = 1 - worley(p*fN)` (inverted so cells become billows [S6 slide 29]); layer three octaves with frequencies doubling (e.g. cell counts 4, 8, 16 for the shape; 8, 16, 32 for detail), weights `0.625, 0.25, 0.125` (our judgement: sums to 1).
  - Perlin-Worley: S6 says Worley is used "as an offset to dilate Perlin noise". The commonly used form is `remap(perlin_fbm, w_fbm, 1.0, 0.0, 1.0)` where `remap(v,a,b,c,d) = c + (v-a)/(b-a)*(d-c)`; a forum report [S22, unverified] says the Worley term must be negated, `remap(perlin_fbm, -w_fbm, 1, 0, 1)`, otherwise black blotches appear where Worley exceeds Perlin. Recognise the error by black patches in the base texture slice; choose whichever has no black blotches and keeps a connected structure (our judgement).
  - Normalise each channel to the full [0,1] range after generation (min/max reduction or fixed analytic scaling).
- Mipmaps: generate 3-4 mip levels with a compute box filter; sample with explicit LOD (`textureSampleLevel`) chosen from the step distance (e.g. `lod = log2(1 + step_world/ texel_world)`); the tile sizes are given under "World scale" below.
- World scale (our judgement): shape tile 6 km (so one 128-texel cell = 47 m), detail tile 600 m (19 m per texel). Cumulus about 1-2 km wide: 1-2 shape tiles across a cloud; the repetition is hidden by the large-scale coverage map and domain warping with the curl noise.
- Sampler: a dedicated `repeat` + linear + mipmap sampler (the lighting group's `lin_samp` is clamp and cannot tile).

#### 3.3.3 Density model (per sample)

Combine the Nubis 2017 and 2022 forms:
```
h   = (r - R_ground - h0)/(h1 - h0)                  // height fraction in the slab
cov, type = weather_map(xz_wrapped)                  // coverage 0..1, type 0..1 (S7: red/green coverage, blue type)
p   = pos + wind*time + h*wind_dir*500               // skew with height [S7: p += height_fraction*wind_dir*500]
profile = vertical_profile(h, type)                  // see below
dim = profile * cov                                  // "dimensional profile" [S8]
if dim < threshold: return 0                         // early out, 1 weather read [S8]
base = shape(p / shape_tile)                         // 4-channel: PW + 3 Worley
low  = base.r (Perlin-Worley) combined with Worley fbm  // S6/S8: composite
d0   = saturate(low_composite - (1 - dim))           // S8: noise_composite - (1 - dimensional_profile)
d1   = remap(d0, detail*detail_amount, 1, 0, 1)      // erosion by high-frequency detail [S7]
density = d1 * h_shape                               // h_shape = height fraction weighting, S8 uses h * pow(d, 0.27) for envelope clouds
```
- Remap-based erosion rather than multiplication preserves density in cloud cores (S7: "remapping prevents a loss of too much density at the core"); coverage inflates clouds via `remap(noise, coverage, 1, 0, 1)` [S7].
- Detail: sample the 32^3 detail only when `d0 > 0` ("cheap work unless potentially in a cloud") [S6 slides 74-77]; distort the detail lookup with 2D curl noise at the base for wispy edges [S6 slide 36]; invert the detail near the cloud bottom for wispy undersides [S6].
- Vertical profile for cumulus (our judgement, normalised): `bottom = saturate(remap(h, 0.0, 0.12, 0, 1))`, `top = saturate(remap(h, 0.55*(0.5+0.5*type), 1.0, 1, 0))`, `profile = bottom*top` with `type` blending a flatter stratus preset (thin: `profile = bottom * remap(h, 0.2, 0.35, 1, 0)`). S8 gives an envelope form: `bottom_gradient = pow(h, 2.0)`, `top_gradient = pow(1 - h, 1.5)`, product normalised; use it if you prefer, rounded tops matter more than the exact curve.
- Anvil (stormy): `cov = pow(cov, remap(h, 0.7, 0.8, 1.0, lerp(1.0, 0.5, anvil_bias)))` [S7].
- Clear-sky early out: a coarse `64x64` coverage mip chain of the weather map; skip rays whose slab entry/mid/exit samples are below the threshold. This is the dominant optimisation for the "mostly clear" desert default (S10: low coverage is "much faster mostly due to the early exit on high transmittance").

#### 3.3.4 Weather / coverage map (procedural, tiling)

`256^2` `Rgba8Unorm`, regenerated on the CPU or a compute pass when `cloud_coverage`/`cloud_type` change (cheap). Channels follow S7: R and G = coverage footprints (Perlin vs Perlin-Worley based), B = type, A = precipitation (S6: red = coverage, green = precipitation, blue = type). Build: low-frequency noise gates where clouds may form, higher-frequency noises composited for individual footprints [S7 slides on cloud map]; the world scale of the map is about 40 km (S7 uses about 100 km^2 maps; S8 uses 16 km per NDF tile). Scroll with the wind; never regenerate the large-scale shape except by blending (weather state blend over 10-30 s: a plain lerp [S7]).
- Fair-weather default: `coverage = 0.25-0.35`, `type = 0.8`, few isolated footprints. `Environment.cloud_coverage` biases `remap(noise, 1 - coverage, 1, 0, 1)`.
- Storm: coverage 0.7, type 1 (cumulonimbus), anvil bias 0.6, precipitation raises absorption [S6 slide 68], darkens bases.

#### 3.3.5 Lighting

Per sample inside cloud, `L += T * (sun_term + ambient_term)` with the analytic per-step integral (below).
- **Material** (clouds are white scatterers): albedo about 1, so `sigma_s = sigma_t`; measured extinction 0.04-0.06 /m for stratus and 0.05-0.12 /m for cumulus [S3 5.2 citing Hess et al]. Use `sigma_t = density * 0.05` to `0.1` per metre (cumulus); at 40 m steps tau per step is 2-4, so analytic integration is essential.
- **Analytic scattering integral** [S3 5.6.3, S11]: per step `S_int = (S - S*exp(-sigma_t*ds))/sigma_t; L += T*S_int; T *= exp(-sigma_t*ds)`. This makes brightness independent of step count; S3 needed 21 steps against 512 for the naive version [S3 Fig 37]; S11 reaches the full-quality look with 1/16 of the steps. Without it, changing the step count changes cloud brightness.
- **Sun term**: `E_sun_cloud = E_toa * T_LUT(h_cloud, mu_sun)` (clouds are above most of the air so they stay warm after the ground goes dark), times shadow `T_sun_march` from the light march (3.3.6), times phase and multiple scattering.
- **Phase** [S3 5.7]: dual-lobe HG, `p = lerp(HG(g0,c), HG(g1,c), w)`; keep a strong forward lobe for the silver lining plus a back lobe so clouds viewed away from the sun are not dull. Values (our judgement): `g0 = 0.75, g1 = -0.25, w = 0.35` (forward-weighted); HG form `(1-g^2)/(4 pi (1+g^2-2 g c)^1.5)` [S3 eq 9; also S8 `HenyeyGreenstein()`]. Schlick approximation `k = 1.55 g - 0.55 g^3`, `p = (1-k^2)/(4 pi (1 + k c)^2)` is a cheaper alternative with larger error at |g| near 1 [S3 eq 10].
- **Multiple scattering** [S3 5.8, eq 19-20 (Wrenninge 2013)]: sum N octaves with `sigma_s' = sigma_s*a^n`, `sigma_e' = sigma_e*b^n`, `p'(theta) = p(theta*c^n)` and require `a <= b` for energy conservation; N = 2 or 3 is enough (S3 used N = 2 for its perf numbers). Starting values (our judgement): `a = b = c = 0.5`. Cheaper alternative for the sun term (Nubis): `direct = T*primary_phase + ms*secondary_phase`, with `ms = remap(dim*step_size, 0.1, 1, 0, 1)*pow(cov*type, 0.25)*pow(attenuated_light, P_d)*pow(h, P_h)` (S8 code; the constants `P_d`, `P_h` are not given).
- **Powder / dark edges** [S6 slides 56-68]: Beer-Lambert for depth, HG for forward scattering, and a "powdered sugar" darkening of thin cloud edges facing the sun; the effect is view-dependent (fades when looking toward the sun). S6 gives no formula text. Common form (our judgement): `light = exp(-d*sigma) * (1 - exp(-2*d*sigma))*2` blended in as `mix(1, powder, 1 - saturate(dot(view,sun)*0.5+0.5))`.
- **Ambient** [S3 5.5.1, S8]: sky SH L0 (non-directional) scaled by an artist factor in [0,1] and desaturated (single-scattering-only blueness would otherwise tint clouds), weighted by a linear height gradient bottom -> top (optionally biased to `[a,1]` to include ground bounce, or sample top/bottom hemisphere of the probe). S8: `ambient_scattering = pow(1 - dimensional_profile, 0.5)` for profile clouds; `pow(1 - saturate(coarse_density), 0.25) * height_fraction` for envelope clouds. Our recommendation: `ambient = lerp(sky_ground_bounce, sky_zenith_rad, h)` from the SH/LUT, times `ambient_scale (0.5-0.8)`, desaturated 30% (our judgement).
- **Golden-hour behaviour**: since `E_sun_cloud` uses the transmittance at cloud altitude, the cumulus top is gold/orange while the base is lit by sky + dust-bounce; with the sun at 6 degrees the shadow side (bases) should be warm grey-violet. Check the validation list.

#### 3.3.6 Light marching

- Samples toward the sun per primary sample: HZD 6 samples in a cone toward the sun (smooths banding, adds ambient-like weighting) with the last one far away for shadows from distant clouds; cheaper density function once the view alpha > 0.3 makes it 2x faster [S6 slides 82-84]. Frostbite: 4 samples with exponentially growing step [S3 5.5.2, S10: "four steps at exponentially increasing size"]. We use 3 / 4 / 5 for Low / Medium / High (our judgement) with distances about `[30, 90, 210, 480] m` (+ `1500 m` far sample at High) (our judgement).
- Light-sample positions are offset by a small cone of random vectors (HZD) or the per-frame jitter; temporal accumulation smooths them [S3 5.5.2].
- Light-march density: use the shape texture only (no detail) beyond the first sample (cheap version) [S6].

#### 3.3.7 Ray marching, reduced resolution, temporal reprojection

- Steps: HZD 64 (zenith) to 128 (horizon) potential steps with a two-LOD sampler (cheap steps until density iso-surface is hit, step back, switch to full) and early exit at alpha 1 or after several consecutive empty samples back to cheap [S6 slides 74-80]. We cannot afford that on an iGPU; instead follow S11: few steps (8-16 per slab pass) with random start offset + analytic integration + temporal filtering gives "similar results with 1/16th the steps" [S11 abstract]; their table on GTX 1080 1920x1080: full res 128 steps 297.7 ms, half res 8 steps 2.3 ms (banded), half res 8 steps jittered 7.5 ms (cache misses), quarter res jittered 2.4 ms [S11 Fig 3]. Note the 3x cost jump from jitter due to texture-cache incoherence (S11); keep jitter per-pixel but use a tiled blue-noise/IGN so neighbours are coherent.
- Our step counts (our judgement): Low 20, Medium 32, High 40 slab steps; step length from slab chord / N; Nubis-style distance step `near 3 m + 60 m*dist/16384` [S8] is for detailed near clouds and does not apply here.
- March extents: ray-shell intersection with the two spheres (`h0`, `h1`); if the ray starts below `h0` the segment is `[t(h0), t(h1)]`. At low elevations (3-8 degrees) the chord is 30-70 km: clamp to the 40 km cap and increase the step length with distance; fade clouds into the horizon with AP.
- Jitter: `start = t0 + (ign(px, frame) + vdc(frame))`: IGN spatial times a per-frame Van der Corput offset (S10 uses Van der Corput for the start offset [S10 6.1]).
- Reduced resolution and reprojection, three options:
  1. **Jitter + EMA** (Frostbite [S3 5.5.3], Hogfeldt [S10 6.1], Gobo [S11]): render at 1/2 res per axis, blend `result = current*alpha + history*(1-alpha)` with alpha 5-10% (S10 5%), reproject history using previous camera; if the reprojected position is off-screen, alpha = 1 and raise the step count for that pixel; add TAA-style neighbourhood clamp on history to kill ghosts [S11 uses Playdead TAA on the low-res buffer].
  2. **Checkerboard / 4x4**: update 1 of N pixels per frame in a 2x2 (or 4x4) tile pattern and reproject the rest: HZD updates 1 of 16 pixels of each 4x4 block per frame in a quarter-res buffer; 10x faster or more; where reprojection fails (screen edges) substitute from the low-res buffer; Cost target about 2 ms [S6 slides 91-93]. Hogfeldt suggests a checker pattern to even out cost [S10 6.2.2].
  3. **Quarter resolution, jitter** (S11: 2.4 ms for the whole cloud scene on a GTX 1080 for their heavy scene).
  Our choice: Medium = option 1+2 hybrid (half-res buffer, 2x2 checkerboard selecting 1 of 4 pixels per frame with an EMA 10% history, so 144k rays per frame at 1920x1200 render res; effectively the full 960x600 buffer refreshed every 4 frames); High = option 1 at half-res every frame; Low = quarter-res every frame.
- Reprojection for sky/cloud pixels (our judgement; the velocity buffer is 0 for the background so reproject yourself, as ARCHITECTURE.md notes): clouds are km away, so camera translation is negligible compared to rotation: use the cloud ray direction `dir` and the previous frame's `view_proj_nj` applied to `camera_pos + dir * D_cloud` with `D_cloud` = transmittance-weighted mean cloud depth of the previous frame (S3 eq 21: `D = sum(T_n*depth_n)/sum(T_n)`; store it in the history alpha channel or a second R16F target). Wind drift is already a slow motion; ignore it in reprojection or lerp by `wind*dt/D`.
- History format: `Rgba16Float` half-res, rgb = scattered radiance, a = transmittance; second target `R16Float` mean depth. Total 960x600x(8+2) = 5.8 MB per history x2 for ping-pong.
- Early exit: stop when `T < 0.01` [S10 6.2.1]; early-out the whole ray when the previous frame's transmittance at that location is 1 and the coarse coverage test is empty, but force a re-march the next frame (checkerboard handles this) [S10 6.2.2].
- Resolve to full resolution: bilinear is enough for the cloud interior; at cloud edges against sun halo use a Catmull-Rom/bilateral; the only depth discontinuity that matters is the skyline against terrain: composite only where full-res `depth == 0` (clouds are always behind the terrain). Because the half-res texels that straddle the skyline were marched in their own directions (sky directions), no bleeding happens (our judgement; verify at the skyline with a high-contrast cloud).
- Composite: `sky = sky*T_cloud + L_cloud` (premultiplied) with AP applied to the cloud's `L` and `T` using the mean-depth trick [S3 5.9.1: sample AP once per pixel at the mean front depth instead of inside the loop]; for clouds far beyond the AP range use the last AP slice.

#### 3.3.8 Cloud shadows on terrain and clouds affecting lighting

- Shadow map [S3 5.9]: a 2D transmittance texture of the clouds projected onto the world assuming a flat ground around the camera; sampled by all opaque and transparent surfaces and by particles. We bake it in "cloud-plane" coordinates:
  - For a ground point `P`, the sun ray hits the slab mid-plane at `Q = P + sun_dir * (h_mid - P.y)/sun_dir.y`. At 10 degrees sun elevation and `h_mid = 3300 m` that is 19 km away horizontally (derived: `3300/tan(10 deg)`), at 6 degrees 31 km. The map must therefore be centred on `Q(camera)`, not on the camera.
  - Map extent +-1.2 km around `Q(camera)` (the basin spans 0.5 km and terrain height adds about 0.3 km to `Q`), `256^2` `R8Unorm`... check storage format limits; use `Rgba8Unorm` or `R32Float` if `R8Unorm` is not storage-capable.
  - Per texel: march the sun ray through the slab (4-6 samples with the cheap density function, analytic Beer), `T = exp(-sum(sigma*ds))`. Update every 2nd or 4th frame, scrolling with the wind (shift the lookup by `wind*dt` between updates to hide update latency).
  - Use: `sun_shadow()` result `*= cloud_shadow(P)`; the same factor multiplies `E_sun_rgb` for lights and the froxel injection (3.2.3) and sky ambient SH (reduce sun term).
  - Cost: 256^2 x 5 samples x (1 weather read + 1 noise read) = 650k reads, about 0.05 ms; our judgement.
- Clouds affecting aerial perspective [S3 5.9.2]: `L_AP' = L_AP*T_cloud + L_cloud_hemisphere` using the mean cloud transmittance and radiance seen from the ground; cheaply, scale the AP in-scatter by `1 - 0.5*overhead_coverage` and add the cloud ambient (our judgement). Cumulus in a mostly clear desert sky barely changes AP; this matters mainly for the stormy preset.

#### 3.3.9 Cirrus (2D layer)

- At altitude 9 km (S8 uses 8000 m for the cirrus sub-layer; S6: 2D alto/cirro above 4000 m "scrolling textures instead of multiple samples"). One ray-plane/shell intersection and 2-3 noise samples; no marching.
- Density via the 2.5D model from S8: `density = remap(type, 0.5, 1.0, remap(type, 0.0, 0.5, cr_streaky, cr_wispy), cr_round)`; `density = pow(density, 1.0 - remap(coverage, 0, 1, -0.9, 0.9))`; `density *= remap(pow(coverage, 3), 0, 0.5, 0, 1)` [S8] where `cr_streaky/cr_wispy/cr_round` are three authored (here: procedural) noise textures. Procedural stand-ins (our judgement): `cr_streaky` = fBM stretched 1:8 along the wind direction (anisotropic coordinates), `cr_wispy` = domain-warped stretched fBM (warp by curl), `cr_round` = isotropic fBM thresholded; one `512^2` `Rgba8Unorm` tiling texture generated at startup holds the three.
- Lighting: single scatter with `E_sun * T_LUT(h_cirrus, mu_sun)` (very little air above it, so it stays orange/pink well after the ground is in dusk: it remains sunlit until about -4 degrees sun elevation (our estimate: Earth-shadow geometry at 9 km), a signature look), phase forward-weighted (HG g about 0.7), plus a bit of ambient; edges thinner than the core brighten via `1 - exp(-density*k)`. Then AP through the full ray length (use the last AP slice and the transmittance LUT `T(0->d)` via the ratio trick: transmittance between two points on the same ray = `T(p0->top)/T(p1->top)`).
- Cost: well under 0.05 ms at 1920x1200 (our judgement).

#### 3.3.10 WGSL notes for clouds

- Use `textureSampleLevel` with an explicit LOD for every 3D noise lookup in the loop; no implicit derivatives.
- Keep the loop `loop { ... break; }` structure with a `for` of constant upper bound (quality-selected via override constants `@id(0) override STEPS: u32`; compile pipeline variants per tier, ~3 variants).
- Compute vs fragment: use compute (8x8 workgroups) writing to a storage texture; easier for checkerboard selection (`if ((x + y + frame) & 3) != 0 { return; }` after loading history).
- Bind group: shape (3D), detail (3D), curl (2D), weather (2D), repeat sampler, history prev (sampled), history out (storage), depth for sky mask, cloud uniform (layer radii, wind, steps, phase, coverage, E_sun_cloud, sky ambient from `SkyLighting`).
- Avoid `pow` with constant exponents in the inner loop where `x*x` etc. works; `exp2` is cheaper than `exp`.

#### 3.3.11 Cost notes for the iGPU

- Reference timings: HZD about 2 ms on PS4 with the 1/16 update scheme [S6]; Frostbite Xbox One 1080p half-res 16 samples multi-scatter N=2: 1.60 ms (worst case looking at the horizon, 3/5 of the screen covered by clouds); 0.91 ms at 720p [S3 Table 4]; Nubis Evolved envelope clouds 1.3 ms with sphere/cone tracing vs 4.2 ms without [S8]; Gobo 2.4 ms for quarter-res jittered on a GTX 1080 [S11].
- Our estimate for Medium on Arc 140V: 0.5-0.9 ms average over the default fair-weather sky (clear-sky early-out), 1.5-2.0 ms worst case for overcast/storm; therefore the stormy preset must drop one tier automatically (dynamic quality hook) (our judgement).
- Bandwidth: shape texture 8 MB, hot region mostly mip 1-2 (about 1 MB) in cache; history targets 5.8 MB each (our judgement).

#### 3.3.12 Pitfalls and recognition

| Artefact | Cause | Fix |
|---|---|---|
| Brightness changes with step count | naive Euler integration | analytic integral (3.3.5) |
| Visible banding layers in the cloud | no jitter | per-pixel jitter + EMA [S10 Fig 6.1/6.2] |
| Noisy, crawling clouds | jitter without history, or history clamp too strict | alpha 5-10%, neighbourhood clamp |
| Ghost trails when turning | reprojection wrong (using velocity buffer = 0) | reproject with previous `view_proj_nj` on mean depth |
| Cloud tiling visible (repeated blobs) | shape tile too small/no warp | 6 km tile + coverage map + curl warp |
| Clouds look like cotton balls / dull | no back lobe, no powder, no ambient gradient | dual-lobe phase, ambient gradient, MS octaves |
| Clouds look flat/cartoon at distance | no AP on clouds | apply AP at mean depth [S3 5.9.1] |
| Horizon hole / floating cloud edge | flat layer, not spherical | spherical shells [S6 slides 70-73] |
| Cost spikes when sun is behind clouds | many dense samples + 4 light samples | early exit at `T < 0.01`; cheap light density |
| Black blotches in Perlin-Worley | wrong remap (S22) | negate Worley term / validate texture slice |

#### 3.3.13 Validation checklist

1. Fair-weather preset at sun 10 degrees: cloud tops golden-white, bases blue-grey-violet; thin edges bright; silver lining when the sun is behind a cloud.
2. Look toward vs away from the sun: toward = bright rim and dark core; away = flatter with visible dark edges ("powder" [S6]).
3. Change step count 16 -> 64: average cloud brightness within 5% (analytic integration check).
4. Rotate the camera fast: no persistent ghost beyond 3 frames; static camera: no shimmer after 8 frames.
5. Cloud shadow patch moves across the sand at wind speed; at 10 degrees sun the shadow position corresponds to the cloud's position 19 km sunward, not directly overhead (sanity of the `Q` mapping).
6. Coverage 0 produces zero cloud cost (pass skipped; check timing).
7. Storm preset: dark base, anvil top, haze: measurable luminance drop on the ground > 3 stops (sun blocked).

---

### 3.4 Night: stars, moon, twilight, exposure

#### 3.4.1 Twilight sky

- Handled by the same model: with the sun below the horizon the Earth-shadow term in the sky-view march (3.1.3) darkens the lower sky and leaves a lit upper atmosphere; combined with the ozone absorption it produces the blue-violet zenith and the purple belt opposite the sun [S1 Fig 9, S3 3.4].
- Stages [S19]: civil 0 to -6 degrees, nautical -6 to -12, astronomical -12 to -18; illuminance at dark limit of civil twilight about 3.4 lux (S18, secondary). At -18 the model's sky-light is nearly zero.
- Make sure the sky-view LUT supports sun zenith up to at least 108 degrees (S14 uses a max 102 degrees for half-precision LUTs, 120 degrees for full precision). For us: allow `mu_sun` down to `cos(108 deg)` for the T LUT and sky-view march; below that use only moon/stars.

#### 3.4.2 Moon

- Illuminance 0.26 lux (full), luminance 3658 cd/m^2, angular diameter 0.488 to 0.568 degrees [S3 4.2]; S18 gives full-moon range 0.05-0.3 lux.
- Disc: render a sphere-shaded disc of angular radius 0.28 degrees: phase via the angle between `sun_dir` and `moon_dir`: Lambert on a sphere with the sun direction expressed in the moon's view frame; albedo from procedural noise (maria = low-frequency dark blobs; craters optional) (our judgement). Alpha-tested edge, anti-aliased by 1-pixel smoothing. Ensure it is occluded by clouds (composite order) and by the terrain (depth test).
- Moon-lit scene: lights use `E_moon_rgb * phase` as a second directional light (cool white; CCT about 4100 K (our judgement)); the sun's sky-view LUT is black at night, the moon's sky-view LUT (`sky_lut_b`) gives the faint moonlit sky glow. Skip it when `E_moon < 0.01` (new moon) and use a constant airglow plus star fill.
- Shadow cascades: when the sun is below `-2 degrees` switch the shadow-casting directional light to the moon (fade shadows over 1 degree to avoid pops); the moon has the same sun-sized shadow penumbra; lower resolution acceptable.

#### 3.4.3 Stars (procedural, no textures)

- Per pixel (sky only, night only): `dir` in world space (rotate with the sidereal rotation `angle = time_of_day*2pi/ (23.934 h)` about the celestial pole elevation = latitude (our derivation)); direction to cell `c = floor(dir_rot * N)` on a cube map or octahedral parametrisation with N cells per axis (cell about 0.1 deg at N = 600 => cells per face); each cell hashes to: star present with probability `p = 0.04`; position jitter inside the cell; magnitude `m = 6 - 5*u^3` (power-law favouring dim stars); radiance `L = L_ref * 10^(-0.4 (m - m_ref))`; colour from a temperature hash (blue-white 10000 K to orange 4000 K) (our judgement). Stars must be sub-pixel: render as a Gaussian of sigma 0.5 px in the screen-space footprint so they do not flicker: scale by the pixel footprint and let TAA settle; temporal jitter of the camera will twinkle them slightly; that is acceptable and realistic.
- Total starlight irradiance is reported as 3e-2 W/m^2 [S3 4.3 citing Jensen]; S3 states no luminance data for stars exist in their sources. The exposures at night make a magnitude-1 star about 2-5 times brighter than the sky background in the exposed image; choose `L_ref` so the brightest stars survive tonemapping when exposure is adapted to EV about -1 (our judgement; calibrate by eye using the validation list).
- Extinction: multiply stars by the transmittance toward the star direction (T LUT at sun-independent ground view ray; at 5 degrees elevation T is about 0.3-0.5 on Earth, our judgement) so stars dim toward the horizon; hide stars where the sky luminance (twilight) exceeds the star's contribution: `visibility = saturate(1 - sky_luminance/threshold)` (our judgement).
- Milky Way: a band along a great circle tilted 60 degrees from the celestial equator: `band = exp(-(lat_gal/0.12)^2)`, modulated by 2-3 octaves of noise; radiance 3-6e-4 cd/m^2 order of magnitude (our judgement), subtle blue-white and some warm dust lanes. Optional.
- Fade in with `saturate((-sun_elev_deg - 3)/9)` (civil twilight 0 to -6 starts the brightest stars) (our judgement).

#### 3.4.4 Moon/stars interplay with fog and clouds

The same froxel volume gets the moon as its directional light at night (cool blue haze with faint shafts); clouds use `E_moon_cloud` for lighting at night (very dark; usually invisible except against the moon glow) so keep the cloud pass but skip the sun-terms (cost saving: reduce steps by half at night) (our judgement).

#### 3.4.5 Exposure adaptation and fp16

- The scene luminance range spans about 15 stops: noon sand about 5,700 cd/m^2 for a mid-grey (0.18 x 100,000/pi) to full-moon grey card about 0.015 cd/m^2 (0.18 x 0.26/pi) (derived). Converted to EV100 via `L = 12.5 * 2^EV / 100` (standard reflected-light formula, not from the S sources): noon about EV 15 (consistent with Sunny-16: f/16, 1/125 s, ISO 100 [S17]); golden hour about EV 12 (derived: grey card at 10,000 lux horizontal -> 573 cd/m^2 -> EV 12.2); full moon about EV -3.
- "Dark but readable" (our judgement): auto exposure range clamped to EV 15 (day) down to about EV -1 at night (not -3), which keeps night readable at about 1.5 stops brighter than a physical full-moon exposure; apply a Purkinje-style desaturation/blue shift below about EV 4: `colour = lerp(colour, luminance*blue_tint, k)` with `k = saturate((4 - EV)/8)` and `blue_tint = (0.75, 0.9, 1.2)`.
- Adaptation speed: bright-to-dark slow (about 2-5 s), dark-to-bright fast (about 0.5-1 s) (our judgement). Time-of-day scrubbing is user driven, so also support a `snap` when the scrub speed exceeds a threshold.
- Pre-exposure and fp16: Rgba16Float subnormals start below 6.1e-5; with moonlight at about 6.6e-6 in "photometric x 2.5e-5" engine units (derived: sunny-16 scale `1/(1.2*2^15) = 2.54e-5`), unexposed night values land in the subnormal range and band. Therefore multiply all radiance by the previous frame's exposure scale at the moment it is written into HDR (Frostbite-style pre-exposure) and rescale when exposure changes (history of TAA/cloud buffers must be rescaled by `exposure_new/exposure_old`). `Globals.sun_illum.w` already carries an exposure scale for this purpose; use it consistently for sun, sky ambient, sky, clouds, fog, stars, moon. (our judgement; `1/(1.2*2^EV)` is the standard saturation-based-sensitivity form (S17 names the model; its formula is in the course notes we could not extract).)

#### 3.4.6 Validation

- Sun -12 degrees: sky dark blue gradient, horizon glow; sand features readable with only about 2% of golden-hour illumination after exposure adaptation (screenshot after letting exposure settle 5 s).
- Full moon high: shadows crisp but dim, sand light blue-grey; moon disc visible and slightly brighter than sky; clouds (if any) edge-lit.
- New moon: stars only, ground dim blue-black but silhouettes of mesas visible against the sky (the sky-glow must be brighter than the ground at the skyline).
- Stars do not shimmer wildly when the camera stands still (TAA stable), and fade near the horizon.
- No banding in the dark sky gradient (look at an exposure-boosted capture).

---

### 3.5 Desert-specific look

#### 3.5.1 Sand rendering (Journey [S12], adapted to a physically based engine)

Journey's key point: the sand does not look like sand because of physical accuracy; it looks like sand because of a handful of perceptual hacks, each added for a reason. Their full list in the order removed in the talk: sharp mips, anisotropic mask, glitter specular, ocean specular, diffuse contrast, detail heightmaps [S12 slides 14-26].

| Journey technique | Mechanism [S12] | Kestrel adaptation (our judgement unless tagged) |
|---|---|---|
| Grain via "sharp mips" | A different sand grain for every pixel; noise normal map with a histogram (most normals up, fewer sideways); box-downsampled mips tighten the distribution (about half as wide each level) so the normals are doubled after every downsample to preserve graininess, doubling disabled on the last few mips [S12 notes 17-20]. Perception: pixel-sized uniform detail reads as grain, larger features read as rubble [S12 note 35]. | Kestrel's sand material has a procedural detail normal layer with distance fade. For sand/dirt: do not fade the grain amplitude with the mip chain; keep the *variance* constant out to about 40 m and fade only beyond. Implement by scaling the detail-normal amplitude by `2^lod` capped (as above) or by generating grain procedurally per pixel (hash on the quantised world position at about 1-2 mm cells) instead of sampling a mipped texture. |
| Anisotropic-filter failure mask | At grazing angles the anisotropic filter breaks (radioactive oatmeal at dune silhouettes); masked the grain-specular by a distance-predictable texture because they could not fix the filtering [S12 notes 32-38]. | If grain is procedural there is no filtering failure; instead fade glitter and grain amplitude by the pixel footprint on the surface: `footprint = length(fwidth(world_pos))`; fade glitter when `footprint > 3 mm`. |
| Glitter specular | Real specular on a grainy normal map looked fine statically but aliased terribly in motion; replaced by a view-dependent "ambient specular / velvet" term (N.V), which is stable [S12 notes 25-30]. Zucconi's version: `G = normalize(tex*2-1); R = reflect(L,G); RdotV = max(0, dot(R,V))`, glitter added on top of the specular, can exceed 1 so HDR bloom spreads it [S13]. | Use a hashed per-grain normal `Ng = normalize(N + gain*hash3(cell))` and a *wide* lobe so a lit grain covers several pixels' worth of view change: `glint = hash_gate(cell, p=0.02) * pow(saturate(dot(reflect(-L, Ng), V)), 24..64) * glint_intensity`, with `glint_intensity` about 20-80 x the diffuse white level; gate by `hash(cell, floor(view_angle_bucket))` so glints stay on for a range of angles. Fade by footprint (above) and by `saturate(dot(N, L))`. Verify in motion (no migraine strobing as in [S12 note 27]); TAA helps but also suppresses sparkle, so apply the glint after TAA or re-add it in the post pass if it disappears (our judgement). |
| Ocean specular | "An ocean-style big column of specular" in the sun reflection; unphysical for sand ("never seen any sand behave this way") but "ended up feeling right", motivated by dunes feeling fluid [S12 notes 39-41]. Zucconi: Blinn-Phong `I = pow(max(0,dot(N,H)), power)*strength`, combined with rim light via `max` to avoid over-brightening [S13]. | The engine's GGX + Schlick Fresnel already produces a broad grazing-angle sheen from low sun on smooth macro dune normals (sand F0 about 0.03-0.04 but F rises sharply near grazing); give sand roughness 0.5-0.7 on the *macro* normal (not the grain normal) and check it first; add an extra `Blinn-Phong` sheen term only if the column does not appear (power 8-24 on the macro normal, strength tuned by eye, max-combined with the Fresnel rim [S13]). |
| Diffuse contrast | Lambert replaced by `saturate(4*dot(N,L))` and `N.y *= 0.3` before the dot; both raise contrast like Oren-Nayar (physical for rough surfaces, rejected for cost) [S12 slides 64-72, notes 42-50]. Oren-Nayar code is on S12 slide 68. | For Kestrel use Oren-Nayar (qualitative) or a cheap approximation `diffuse = saturate(dot(N,L)*1.6 - 0.15)` (our judgement), applied only to sand materials and strictly combined with the shadow map (it must not light surfaces facing away from the sun). Keep terminator contrast high: golden-hour sand needs a hard light/dark transition. |
| Detail heightmaps | Dunes = low-res (256 x 512) B-spline-interpolated base heightmap + a tiling detail heightmap blended by slope (X or Z column by larger derivative, lerp shallow/steep) [S12 notes 53-54]. | Kestrel's terrain: add an analytic ripple layer in the shader (below) and rely on existing parallax (`height_scale`) for close range; the normal at the dune crest is what drives the grazing-light drama. |
| Wind ripples | Zucconi part 6: blend a shallow and a steep ripple normal by steepness `saturate(dot(N_world, up))^p`, with a mask for the orientation [S13]. | Procedural: `h(x,z) = A * sin(k * dot(xz, wind_dir) + warp(xz))` with `warp = 0.6*noise(xz*0.3)`, wavelength 6-14 cm on windward flats, 2-4 cm in turbulent patches; amplitude 4-10 mm; normal from the analytic derivative; fade by `saturate(dot(N_macro, up))^2` and by distance (beyond about 15 m use ripple normals at macro scale only, to avoid aliasing; at 60 m fade out completely). |

Sand colour/lighting numbers (our judgement): dry sand broadband albedo 0.30-0.40; sunlit golden-hour sand should reach about 2.0-2.6 (engine units) before the sRGB OETF when E_toa sun is 3.2 (diffuse E/pi at normal incidence times T); wet/dark packed dirt 0.15-0.25; sandstone 0.25-0.40 with orange-red hue. Specular: F0 0.035; roughness 0.55 for the macro surface.

#### 3.5.2 Sampling noise for dithering and jitter

- Interleaved gradient noise: `ign(x,y) = fract(52.9829189 * fract(0.06711056*x + 0.00583715*y))` with integer pixel coords [S23, snippet only; constants not confirmed against Jimenez's original slides]. Animate by adding a per-frame offset to `x`/`y` (the commonly used offset is `5.588238 * (frame % 64)` per axis, from memory, unverified). IGN is spatially smooth, TAA-friendly and costs 3 ALU.
- Cloud/fog start offsets: IGN + per-frame Van der Corput term [S10]. Blue noise is better for fog shaft dithering [S16 uses a blue-noise texture shifted per frame by a low-discrepancy offset; the offset is `(1259, 1277)*time`-based in the shader]. Generate a `64x64` blue-noise texture at startup with void-and-cluster or a cheaper approximation (a few iterations of a high-pass filtered white noise permutation) (our judgement; there is no texture file).
- Always add 1/255 TPDF dither at the very end of the tone-map to hide 8-bit banding in smooth skies (S16 adds `(2*rnd - 1)/255`).

#### 3.5.3 Wind-blown dust and sand sheets near the ground

Not covered in detail by any read source; the structure is derived from S5 (density = animated noise with vertical exponential attenuation, scattering stored per voxel [S5 slide 37]) and S8 (rotating noise lookups for vortices [S8 slides on the mesocyclone: sample position rotated around a centre by an angle that depends on ring and time]) plus our judgement.

- **Dust haze** is the froxel layer of 3.2.3; add a wind-advected noise term `1 + 0.6*(noise(p*0.008 - wind*t) - 0.5)` so haze pulses with gusts.
- **Sand sheets (saltation)**: a thin ground-hugging layer (0-0.4 m) of moving sand streaks in the wind direction. Implementation as a decal-like shading term on the sand material: `streak = noise2D(vec2(dot(xz, wind_dir_perp)*4.0, dot(xz, wind_dir)*0.8 - wind_speed*t*3.0))` thresholded, adds a slight brightening/dimming of albedo (+/- 8%) and a small bright pixel-scale glint boost; gust strength from a large-scale noise multiplier; amplitude proportional to `wind_speed^2` above a threshold (our judgement). Plus billboard particles hugging the ground, additive-alpha, lit with the sun colour and sky ambient and applying AP (the particle pass already exists).
- **Dust devils**: a rotating vertical column of particle sprites (about 60-150) with height-dependent angular speed (higher = faster, wider cone), a base dust skirt, 15-40 m tall, lifetime 20-60 s, translating at 0.5-1 x wind speed; also injects a density blob into the froxel volume (cylinder with `sigma = 3e-3`, radius 6-12 m, tapering with height) and a spot of upward wind that animates nearby props. Rotation of the noise lookups for the visual swirl as in S8 (`GetRotatedPosition(sample_position, centre, time_offset*ring_rotation_speed[n] + ring_skew[n])`, speeds differing per ring/height, S8 slides on superstorm animation).
- **Drifting dust motes** in sunbeams: 100-300 camera-local particles (spawn in a 30 m cube around the camera), slow drift with wind + turbulence, brightness `E_sun * HG(g, cos) * vis`, size 1-3 mm (about one pixel at 1-2 m). In screen space they read as sparkles; tie visibility to the froxel density so they only appear where there are light shafts.
- **Footstep puffs/impacts**: pooled particles using the same lighting (sun + sky SH + AP).

#### 3.5.4 Heat haze / shimmer

Post effect after TAA (our judgement; structure per S24 snippets: scrolling noise offsets a lookup into the already-rendered frame, masked so it stays local; depth scaling `1/(1+depth)` also mentioned there):
- Displace the HDR/LDR colour lookup: `uv' = uv + amp * (n.xy - 0.5) * mask`, with `n` = two scrolling noise octaves (speed 0.2-0.6 uv/s, frequency 60-120 cycles across the screen, stretched vertically 2:1 to look like rising air).
- Mask: ground-hugging haze visible mostly near and above the horizon line of hot sand: `mask = smoothstep(0.0, 0.1, depth_distance/300 - 0.2) * exp(-abs(elevation_angle)/0.06)` (a band within about 3-4 degrees of the horizon) times `sun_heat = saturate(sun_elev/40)` (strongest at noon, disappears at dusk and at night) (our judgement). Amplitude 0.5-1.5 px at 1920x1200 for subtlety.
- Depth-aware rejection: sample the depth at the displaced uv; if it is nearer than the origin depth (a foreground object), cancel the displacement to avoid halos around cliffs, weapons and the HUD (UI is drawn after).
- Cost: one extra texture fetch per pixel plus 2 noise fetches, about 0.1 ms; exclude the viewmodel region (draw order: apply before the weapon? The weapon is drawn in the forward pass, so mask it using depth in [0.9,1] (the VIEWMODEL compressed depth range in ARCHITECTURE.md) to skip it).
- Interaction with TAA: apply after TAA to prevent the history from learning the shimmer; or apply before and rely on 4% history; before is smoother but blurrier (our judgement). Choose after.

#### 3.5.5 Golden-hour colour and contrast references

Measurable targets are in section 4. Look levers (our judgement):
- Warm, low, strongly directional key (3000-3800 K) + cool, dim, large fill (9000-12000 K skylight) => deep blue-violet shadows. The blue in shadows comes from the sky-light only (no fake ambient tint), which is why the ambient must come from the sky model (3.1.5) rather than a hand-set purple (the current "dim and purple" look).
- Atmospheric depth: far mesas lighter, less saturated, bluer in shadow side and warm on the lit side because AP in-scatter near the sun is Mie-forward-scattered orange; keep AP strong between 500 m and 5 km.
- Tonemap/grade (belongs to the post owner): filmic shoulder with a gentle highlight roll-off so the sun-side horizon does not clip to white; saturation boost of 5-10% in midtones; keep the sky from desaturating to grey at golden hour (watch for the tone-mapper's hue skew). Avoid a global purple split-tone.
- Detail: sun-baked contrast means deep black-ish blue in cliff crevices (AO matters; local shadow term) while sunlit faces glow orange; do not lift shadows with a global fill.

#### 3.5.6 Validation checklist

1. Sand at 10 degrees sun: sunlit side orange-gold with visible fine grain at 1-5 m; shadow side blue; glints sparkle on the sunlit side when moving (not when static); strong brightening in the sun's reflection direction at grazing angles (ocean specular).
2. Zoom into sand at 20 m: grain contrast does not fade to a smooth plastic surface [S12 note 17 vs 35].
3. Ripple normals visible at 1-10 m, absent beyond 60 m, no moire.
4. Heat haze only on the far horizon band, 1 px amplitude, vanishing at dusk.
5. Dust: visible shafts in dust behind the player's shadow; wind gust visibly increases dust motion within 2 s.

---

### 3.6 Time-of-day: sun and moon position, key/fill balance

#### 3.6.1 Sun position (NOAA [S15])

Inputs: `lat` (deg, north positive), `lon` (deg, east positive), `day_of_year N`, local clock `hour` (0..24), `timezone` (hours from UTC).
1. `gamma = 2*pi/365 * (N - 1 + (hour - 12)/24)` (use 366 in a leap year) [S15].
2. `eqtime = 229.18*(0.000075 + 0.001868 cos(g) - 0.032077 sin(g) - 0.014615 cos(2g) - 0.040849 sin(2g))` minutes [S15].
3. `decl = 0.006918 - 0.399912 cos(g) + 0.070257 sin(g) - 0.006758 cos(2g) + 0.000907 sin(2g) - 0.002697 cos(3g) + 0.00148 sin(3g)` radians [S15].
4. `time_offset = eqtime + 4*lon - 60*timezone` (minutes); `tst = hour*60 + time_offset` minutes (true solar time); `ha = tst/4 - 180` degrees (positive after solar noon) [S15].
5. Zenith: `cos(zen) = sin(lat) sin(decl) + cos(lat) cos(decl) cos(ha)`; elevation `el = 90 deg - zen` [S15].
6. Azimuth: NOAA gives `cos(180 - az) = -(sin(lat) cos(zen) - sin(decl))/(cos(lat) sin(zen))`, azimuth clockwise from north [S15]. A branch-free equivalent (our derivation; checked against NOAA at noon and at +-75 degrees hour angle): `az = atan2(sin(H), cos(H) sin(lat) - tan(decl) cos(lat)) + pi`, with `H` the hour angle in radians (positive afternoon).
7. World direction: define world axes `+x = east`, `+y = up`, `-z = north` (our judgement; pick one convention and document it). `sun_dir = (sin(az) cos(el), sin(el), -cos(az) cos(el))`.
8. Sunrise/sunset reference [S15]: zenith 90.833 degrees (refraction + disc) -> `ha = +-acos(cos(90.833 deg)/(cos(lat) cos(decl)) - tan(lat) tan(decl))`. Apply a refraction lift of about 0.5 degrees near the horizon for the visual sun (the atmosphere LUT has no refraction); optional.
9. Game-friendly simplifications: fix `lon = 0`, `timezone = 0`, `N` per scenario, `lat` 30-36 degrees north (a Mojave/Sonoran-like desert) (our judgement). `Environment.time_of_day` in hours = local solar time (set `eqtime = 0`, `time_offset = 0` to skip steps 1-2) is acceptable.

#### 3.6.2 Moon position (our judgement; no source read for lunar ephemeris)

Simplified: the moon follows the same hour-angle geometry with `H_moon = H_sun - 2*pi*phase` (phase = lunation fraction: 0 new moon, 0.5 full) and a declination that wanders within about +-5.1 degrees of the sun's: `decl_moon = decl_sun + 0.09*sin(2 pi * t_days/27.2)` (radians; 0.09 rad = 5.1 degrees, 27.2 days = draconic month; our judgement, from memory). At full moon the moon is opposite the sun (rises at sunset). Disc illumination fraction `0.5*(1 - cos(2 pi phase))`; full-moon `E_moon = 0.26 lux` [S3]; scale by `illum_fraction^1.6` (our judgement; real brightness falls faster than the lit area). Moon orientation: fixed texture/noise orientation, no libration.

#### 3.6.3 Worked table (derived; lat 36 degrees N, equinox decl = 0, lon-corrected solar time)

`sin(el) = cos(36 deg) cos(H) = 0.809 cos(H)`, azimuth from `atan2(sin H, 0.5878 cos H) + 180`.

| solar time | H (deg) | elevation | azimuth (deg from N, clockwise) | note |
|---|---|---|---|---|
| 12:00 | 0 | 54.0 | 180 | noon |
| 13:00 | 15 | 51.4 | 207 | |
| 14:00 | 30 | 44.5 | 233 | |
| 15:00 | 45 | 34.9 | 249 | |
| 16:00 | 60 | 23.9 | 257 | |
| 17:00 | 75 | 12.1 | 261 | golden hour begins to peak |
| 17:30 | 82.5 | 6.1 | 264 | |
| 18:00 | 90 | 0.0 | 270 | sunset (geometric) |
| 18:30 | 97.4 | -6.0 | | end of civil twilight [S19] |
| 19:00 | 104.9 | -12.0 | | nautical |
| 19:30 | 112.5 | -18.0 | | astronomical |

Default time of day for screenshots: 17:10 (sun about 10 degrees) (our judgement). Summer solstice (decl +23.4 degrees) at 36 N has noon elevation 77 degrees and sunset about 19:00; winter has noon 30 degrees (decl -23.4): the sun is always low, so winter is a permanent "long light" option.

#### 3.6.4 Key/fill balance across the day (targets; see section 4 for numbers)

- Noon (el 60 degrees): key:fill (sun on a horizontal surface : sky on the same surface) about 5:1 [S17: 100,000 vs 20,000 lux]; shadows are mid-blue and not very dark; flat light.
- Golden hour (el 10 degrees): key:fill on sun-facing surfaces about 8-12:1 (derived: about 50,000 lux sun on a perpendicular surface vs about 5,000 lux sky on a vertical surface, section 4); fill much cooler than key (about 3800 K vs about 10,000 K).
- Dusk (el 0 to -6): key disappears; ambient is the sky; contrast collapses; add cool fill and eventual night.
- Night: moon key 0.26 lux vs sky fill < 0.01 lux: moon:fill can be 20:1 but both are tiny; the exposure rescales them.
- Crossfade: the sun/moon switch of the shadow caster at -2 degrees (3.4.2).

---

## 4. Golden-hour and night look targets (measurable)

All values are targets for tuning by screenshot measurement; derivations are marked. Mean sRGB values are post-tonemap guesses and must be re-baselined once the post owner fixes the tonemap.

### 4.1 Illuminance and colour by sun elevation

Sun perpendicular illuminance `E_perp = 126,000 lux * T_sun_mean` where `T_sun` from 3.1.6; horizontal = `E_perp * sin(el)`. Sky illuminance on a horizontal plane is the integral of the sky-view radiance (our estimate, since we did not read measured data; check against the engine's own SH once implemented).

| sun elevation | sun colour (R:G:B normalised to G, derived) | approx CCT | E_perp (lux) | E horizontal sun | sky horizontal (our estimate) | key:fill on horizontal | notes |
|---|---|---|---|---|---|---|---|
| 60 deg | (1.0, 0.95, 0.85) approx | about 5500-6000 K | 95-110k (S17: > 100k) | about 85-95k | about 15-20k [S17: about 20k] | about 5:1 | |
| 30 deg | (1.1, 1.0, 0.7) | about 5000 K | 80-95k | about 40-47k | about 10-14k | about 3.5:1 | |
| 10 deg | (1.57, 1.0, 0.48) derived | about 3800 K derived | about 55k (with default Mie: 126k x mean T about 0.45) | about 9-10k | about 3-5k | about 2-3:1 horizontal; 8-12:1 on sun-facing vertical | the "golden hour" target; with Mie x5, E_perp about 38-42k |
| 5 deg | (2.30, 1.0, 0.26) derived | about 2800 K derived | about 25k | about 2k | about 1.5-2.5k | about 1:1 | |
| 0 deg | T about (0.05, 0.004, 4e-5) [S3] | below 2000 K | about 6k (R channel only) | about 0 (disc on horizon) | about 400 total per S18's "sunrise or sunset on a clear day" | | sun disc dim red |
| -6 deg | 0 | n/a | 0 | 0 | about 3.4 lux at the dark limit of civil twilight [S18] | | |
| -12 deg | 0 | | | | about 0.01-0.1 (our estimate) | | |
| night, full moon | cool white (our judgement 4100 K) | | 0.26 [S3] | | < 0.01 airglow/starlight (S18: moonless clear night 0.002 lux) | | |

Sky colour targets (before exposure; ratios, our judgement from model behaviour):
- Zenith/horizon luminance ratio at 60 degrees: zenith about 0.4-0.6 of horizon luminance at the sun side horizon; at 10 degrees sun-side horizon about 5-15x zenith luminance; antisolar horizon about 1.5x zenith.
- Zenith hue (sRGB, mid exposure, 10 degrees): deep blue (0.15, 0.25, 0.55); sun-side horizon (1.0, 0.65, 0.35); antisolar horizon (0.75, 0.55, 0.65) pink-lavender. These are look targets, not model outputs; if the model deviates by more than about 25% in any channel, suspect coefficients first.

### 4.2 Exposure values (EV100)

| condition | EV100 (derived from illuminance; formula `L = 12.5*2^EV/100`, grey card albedo 0.18) | exposure scale (saturation-based, `1/(1.2*2^EV)`, S17 names the model) |
|---|---|---|
| noon, sun 100k lux | about 15 (S17 Sunny-16) | 2.54e-5 |
| golden hour 10 deg | about 12 | 2.0e-4 |
| sunset 0 deg | about 9 to 10 | 1.0e-3 |
| civil twilight end (-6 deg, 3.4 lux) | about 3 | 0.07 |
| full moon (0.26 lux) | about -3 (physical) / clamp at -1 for readability | 6.7 (physical) / 1.7 |
| starlight only (0.002 lux) | about -8 (physical); clamp at -1 and accept noise-limited darkness | |

Auto-exposure target: mid-grey of the weighted luminance histogram at 0.18 after tonemap, with a compensation bias of +0.3 EV at golden hour so the shadows stay deep and the sky not washed (our judgement); clamp EV in [-1, 15]; bias controllable via `Environment.exposure_bias`.

### 4.3 Look-target checklist (screenshot-measurable)

1. Golden hour (17:10): ratio of average sunlit-sand luminance to average shadow-sand luminance (same material) between 5:1 and 12:1 (2.3-3.6 stops); shadow hue bluer than lit hue by at least 20 degrees on the HSV hue circle; sunlit sand hue orange-gold (HSV hue about 25-40 degrees), not red.
2. Sky/horizon: sun-side horizon warmer than antisolar by at least 15% in R/B ratio; sky gradient monotonic (no bands); no clipping of the sky below the sun beyond 12 degrees from the disc.
3. Far mesa (3 km): luminance contrast against the sky reduced to 30-60% of near-field contrast; hue between its albedo colour and the horizon sky colour.
4. Overall frame: average luminance of the frame at golden hour about 0.2-0.3 (display-referred, linear) at the default exposure; no more than 2% of pixels clipped (except the sun).
5. Night (full moon): average sand luminance about 8-15% of display white after adaptation, mostly blue-grey (R:G:B about 0.75:0.9:1); sky near the moon visibly lighter; stars visible at zenith.
6. Time scrub 12:00 -> 18:30 at 1 minute/s: sun colour continuous, ambient tracks sky, no flicker, shadows do not pop.

---

## 5. Gaps (what we could not find or verify)

1. **Absolute pixel-level constants of the HZD/Nubis cloud shaders**: the vertical-profile presets (stratus/cumulus/cumulonimbus gradients), Beer-powder exact expression, the HG g values, cone-sample offsets and `P_d/P_h` multiple-scatter powers are in the GPU Pro 7 chapter or the talk video, neither of which we could read. S6, S7 and S8 gave structure and several shader fragments only. All numeric profile/phase/MS values in 3.3.5 are our judgement and need artistic tuning.
2. **Lagarde/de Rousiers course-notes section 5.1** (EV, saturation-based sensitivity formulas): downloaded (45 MB) but text extraction timed out. The exposure formulas `1/(1.2 * 2^EV)` and `L = 12.5*2^EV/100` are standard but unverified against the notes.
3. **Zucconi's original Journey tutorials** were blocked by a bot challenge; only parts 4-6 via a Russian translation were read, and the glitter threshold logic there looks inverted; we did not rely on it for numbers.
4. **Journey's exact "velvet" glitter equation** (S12 note 28-30 says N.V "ambient specular" and shows equations on a slide we could not render); our glint formulation is a plausible stand-in, not a replica.
5. **Bruneton & Neyret 2008 paper**, Preetham, Hosek-Wilkie: not read (not needed for the recommended design). Bruneton's LUT sizes (transmittance 256x64, scattering 256x128x32) were not verified.
6. **Red Dead Redemption 2 atmosphere slides** (the best production reference for froxel fog + clouds + dust at 60 fps): PPTX only (232 MB), not fetched.
7. **Heat haze, dust devils, sand-sheet rendering**: no authoritative engine write-up found or read; 3.5.3-3.5.4 are our own designs based on S5/S8 structure and search-snippet descriptions (S24). Visual quality needs iteration with screenshots.
8. **Cloud-shadow-on-terrain details** beyond S3's short description (2D transmittance texture projected assuming flat ground): the cloud-plane mapping `Q = P + sun_dir*(h_mid-P.y)/sun_dir.y` and the 19-31 km offset at low sun are our derivation; verify with a debug view.
9. **Measured sky-illuminance values** (diffuse sky vs sun at 10 and 30 degrees) and golden-hour CCT: not found in a primary source; table 4.1 uses model-derived values and S17/S18 order-of-magnitude figures. Calibrate against the implemented model, not the table.
10. **Moon ephemeris and star catalogue**: no source read; star field and moon position are simplified (3.4.3, 3.6.2). If accuracy matters later, use the Yale Bright Star data compiled offline into a procedural table.
11. **wgpu 31 storage-texture format support** (`r8unorm`, `rg11b10`, `rgba16float` write-only at 3D): not verified against the wgpu 31 docs; briefs assume `rgba16float`/`rgba8unorm` storage (core WebGPU) and flag R8 as unverified.
12. **Performance on Arc 140V**: all costs are extrapolations from other hardware (GTX 1080, Xbox One, PS4, iPhone 6s); no measurement possible in this research task. The kestrel `--bench` per-pass timers must confirm the Medium budget (about 1.5 ms) early.
13. **Interaction with the engine's exposure convention**: `Globals.sun_illum.w` is documented as `2^bias`; we recommend a pre-exposure scheme in 3.4.5 that must be reconciled with how `post` applies exposure; needs a decision by the lighting/post owner.
