# Wave 4 W1: water surface — guide notes

Scope: `crates/kiln_render/src/water/**`, `crates/kiln_render/src/shaders/water*.wgsl`,
`crates/kiln_render/src/passes/water.rs`, `crates/kiln_render/tests/water.rs`,
`crates/kiln_lab/src/waterscene.rs`.

## Blueprint Bin guides

### guides/add-water/ocean-waves/README.md
- Path: `/data/blueprintbin/library/guides/add-water/ocean-waves/README.md`
- Used for: choosing which of the two ocean-wave implementations to read for the spectrum and dispersion
  formulas.
- What I took: the pointer to the FFT-ocean and spectral-cascade guides; no formulas of its own.
- Missing/wrong: it is only an index and does not say how to build a non-FFT (direct-summation) wave set, which
  is what the task's design requires.
- Rating: 2 (routing only).

### guides/add-water/ocean-waves/ocean-waves--gasgiant-fft-ocean.md
- Path: `/data/blueprintbin/library/guides/add-water/ocean-waves/ocean-waves--gasgiant-fft-ocean.md`
- Used for: the directional JONSWAP wind-sea spectrum (`alpha = 0.0081`, `gamma = 3.3`,
  `sigma = 0.07/0.09`, `exp(-1.25 (p/omega)^4)`), the TMA finite-depth factor, the `2 cos^2(theta) / pi`
  directional factor, finite-depth dispersion `omega = sqrt(g k tanh(k d))`, the horizontal Gerstner spectra
  `i h k / |k|`, and the Jacobian `J = (1 + lambda Dxx)(1 + lambda Dzz) - lambda^2 Dxz^2` used for foam.
- What I took: the JONSWAP shape and TMA correction fed into a wavenumber-space density, the cos-squared
  spreading (zero for waves opposing the wind), and the Jacobian formula. The task fixes direct summation and
  band tiles rather than the guide's FFT, so I used the guide's spectrum and formulas, not its transform.
- Missing/wrong: it assumes a supplied peak frequency and FFT grid; it gives no target significant-wave-height
  normalisation, no rule for choosing the strongest integer `(m, n)` pairs per tile band, no common amplitude
  rescaling across bands, no chop reduction until the Jacobian bound holds, and no CPU/GPU agreement recipe.
  Its "disable lateral displacement and verify J = 1" check was adapted to the Jacobian test.
- Rating: 4 (gave most of the concrete spectral formulas; the missing pieces are integration policy).

### guides/add-water/ocean-waves/ocean-waves--popov72-oceandemo.md
- Path: `/data/blueprintbin/library/guides/add-water/ocean-waves/ocean-waves--popov72-oceandemo.md`
- Used for: cross-checking the JONSWAP parameters and the finite-depth frequency-derivative factor
  `d omega / d k = g (tanh(qd) + qd / cosh^2(qd)) / (2 omega)`, and the direction spreading description.
- What I took: the frequency-derivative formula (used to convert `S(omega)` to `P(k)`), and confirmation of the
  sigma split and TMA factor. I did not use the polynomial spread coefficients (the simpler `cos^2` spreading
  from the other guide is enough and is also stated in the wave-harmonic-crest notes).
- Missing/wrong: the guide explicitly says the seed pairing, FFT shader bodies, merger shader and settings
  defaults are not supplied; `peakOmega` is an external input and the turbulence/readback design is
  WebGPU-specific and out of scope for a direct-summation CPU/GPU tile method.
- Rating: 3 (one useful derivative formula, otherwise FFT-specific).

### guides/add-water/water-surface-effects/water-surface-effects--wave-harmonic-crest.md
- Path: `/data/blueprintbin/library/guides/add-water/water-surface-effects/water-surface-effects--wave-harmonic-crest.md`
- Used for: the depth-aware refraction rule (scale the screen offset by water thickness before sampling;
  probe the offset depth first; if it hits foreground, revert both colour coordinate and depth together) and
  the absorption/scatter composition (`exp(-absorption * d)` plus the lost fraction as scatter).
- What I took: the probe-before-sample/reject-foreground rule and the two-term transmittance/scatter split.
  This is implemented in `shaders/water.wgsl` steps 4 and 5.
- Missing/wrong: no concrete constants for refraction strength, no clamp values, no caustics or foam pattern
  formulas, and its depth convention is reversed relative to Kiln's reverse-Z, so the comparison had to be
  restated (`depth_at_offset > surface_depth` means foreground). The guide's worked example does not cover
  soft-edge waterlines or sky/sun reflection.
- Rating: 4 for the refraction rejection rule, 2 for the rest.

## Not covered by any guide (built from the task design / first principles)
- The four periodic band tiles, integer wavenumber selection by energy, common Hs rescaling, CPU fixed-point
  inverse for `height_at`, and the chop bisection against the Jacobian bound.
- The camera-centred tensor-product surface grid with per-vertex filtered band displacement, the open-sea vs
  bounded-body shader variants (omitting `discard` on open sea so early-Z stays enabled), band fade into
  roughness, sky/sun/local reflection and the `water_reflection` hook, foam noise texture, and the HDR probe.
- No Blueprint Bin guide covers those pieces or the lab scene; they follow `docs/wave4/W1-water.md` directly.

## Library usefulness overall
The ocean-waves guides were useful as a compact formula sheet (rating 4 for the FFT-ocean guide), but the
task's direct-summation band-tile method and the CPU/GPU agreement tests had to be designed without them.

## Second pass (W1b)

No new Blueprint Bin guides were opened in this pass; it reused the JONSWAP/TMA/dispersion formulas recorded
above and the task specification.

- Task 1 (full spectrum): split each band's wavelength range into 4 equal-log sub-ranges (band 0's open upper end
  capped at its 256 m tile so no tile wave is excluded), gave each sub-range a quarter of the band's waves with the
  5 degree / 5 percent near-duplicate rule, and allocated each sub-range the numerically integrated directional
  spectrum variance (64-point Simpson in log wavelength, angular spreading integrated analytically to 1 over the
  wind hemisphere). Selection is stratified into four log-wavelength bins inside each sub-range before filling the
  remaining slots by energy; plain top-energy selection clustered on the long-wave edge and missed the slope
  variance (T2). Global rescale factors: wind 3 m/s 0.81278, wind 8 m/s 0.81241, wind 15 m/s 0.84065.
- Missing-slope roughness: Cox-Munk `mss_total = 0.003 + 0.00512 U`, `mss_missing` from unresolved slope
  variance, `alpha^2 = clamp(0.0004 + mss_missing, 0.0004, 0.09)` computed per body in `passes/water.rs` and passed
  in the body uniform. `water_reflection` now passes GGX alpha (sqrt of alpha^2) to `d_ggx`/`v_smith_ggx`, and the
  local-light Surface gets perceptual roughness `sqrt(alpha)` to match `pbr.wgsl`.
- T4 loss found: the old single geometric grid reached cell sizes >7.5 m beyond about 95 m from the camera, so the
  vertex band filter dropped band 0 (and bands 2/3 beyond a few metres), flattening the outer part of a 200 x 200 m
  top-down view. `build_grid` now uses three spacing segments: 45 fine geometric steps, a 25-step 7 m plateau that
  keeps band 0 tessellated (>=4 samples per 30 m wavelength) out to about 240 m, then geometric growth to 16 km.
  Std of reconstructed depth height 1.2128 m vs Hs/4 1.2041 m and height_at std 1.2370 m (ratios 1.007, 0.980).
- Sun glitter: T5 uses time of day 17.271873 h (sun elevation 20.00 degrees) and a 1600x200 view at fov 58 degrees
  with horizon at 40 percent from the top; 99.5th/median luminance ratio 6.924 within 10 degrees of sun azimuth
  and 1.830 beyond 50 degrees (linear HDR readback). T6 consecutive-frame mean |dL|/mean L is 0.0096 (< 0.12).
- Foam: shore foam is keyed to vertical water depth 0.0..0.35 m, with a lace noise pattern anchored to the
  displaced world position (moves with waves) and translated along the negative bathymetric depth gradient (toward
  shore), width growing with local wave elevation, plus a thin dense waterline line; deep-water crest foam uses
  the Jacobian with thresholds tuned to the full-spectrum wave set. T7 coverage 30.5 percent in the 0.02..0.30 m
  strip with 67.5 connected patches per 10 m shoreline; T8 deep foam 0.24 percent at wind 3 and 1.50 percent at
  wind 15. A debug mode 3 (`KILN_WATER_DEBUG_FOAM=3`) was added for the tests (foam, sqrt-depth, marker with
  Neutral-safe offsets); mode 1 remains the existing red mask.
- Task 4: moved `sea_low` to eye (-12, 0.45, -4) looking at (-4, 0.18, -60), over 8 m from every prop; changed the
  lab sea bed to a 1-in-12 slope from 0.5 m above to 12 m below water on a 312 m grid; added `glitter` and `foam`
  lab views for the review pictures. T9 pond-at-night test passes (worst wet/dry luminance ratio 0.824).
- Checks: water tests 23 passed (14 existing + T1..T9), kiln_render 86 unit + 5 headless passed, kiln_lab 11
  passed; water bench GPU 1.2865 / 1.2105 / 1.1711 ms at 1920x1200 High over three 3 s runs; 24 pictures in
  `captures/w4-W1b/`. I cannot view images, so picture appearance was not judged by me.

## Third pass (W1c)

No new Blueprint Bin guides were opened in this pass; the JONSWAP/TMA/dispersion and refraction-rejection notes
above were reused as recorded, and the foam/history design follows `docs/wave4/W1c-water-polish.md`.

- Task 1 (sharp bed): the refraction offset now uses a smooth normal from bands 0 and 1 plus 30 percent of band 2,
  taking only the world-horizontal surface tilt (so flat still water has zero offset). Sideways shift at the bed is
  capped at 0.08 * vertical depth metres, converted to pixels at the bed distance, and at most 2 percent of screen
  height. The unresolved slope variance (0.49 * band-2 + band-3, faded with distance) becomes a 4-tap blur of the
  refracted colour, radius clamped to 2 pixels and growing with depth, zero below 0.15 m. Debug mode 4 exposes the
  pixel offset normalised by the 2 percent cap for U3. Pre-fix baseline recorded with U1/U2: U1 sharpness ratio
  0.894 at wind 3 and 0.929 at wind 8 (both passed before the fix); U2 tangential/radial energy ratio differed from
  dry by 5.7 percent and 1.7 percent (also passed before the fix). Post-fix: U1 0.810 / 0.891; U2 rel diff 0.154 /
  0.057; U3 1000 pixels max offset 0.372 px, worst/limit 0.046; U4 dry/wet checker edges matched within 1 px at
  1.0000 both ways.
- Task 2 (foam): foam coverage is continuous; the noise texture alpha channel is now a tileable 16-cell Worley
  F2-F1 bubble-rim field, sampled at 0.56 m (3.5 cm cells) and 4.8 m (30 cm cells) in rest space and faded with
  pixel footprint; shore edges use a finite-difference lace slope to keep the 0.1..0.9 transition at least 4 cm on
  the surface close up and at least 1.5 pixels away. Foam albedo is 0.5 at coverage 0.3 to 0.75 at coverage 1, with
  bubble normal perturbation and `color = mix(water * night_dim, foam_col, foam)` (night_dim = 0.05 + 0.95 * day)
  so foam-covered pixels go dark at night; measured U5 partial-coverage fraction 0.577, U6 std/mean 0.173, U7
  foam/white-diffuse ratio 0.670. Crest foam is built by a new 256 x 256 Rgba16Float ping-pong history pass in
  `passes/water.rs` (`water_history.wgsl`) driven by band 1's Jacobian (61 m tile matches band 1's tile period so
  the history wraps in step with the waves), source `clamp((0.960 - jac) / 0.020, 0, 1)`, decay tau 1.5 s
  (`dt` clamped to 0.25 s, reset on wave rebuild/first frame). U9 at wind 15: peak coverage 0.986 at rest point
  (-1.16, 0.52), +1 s ratio 0.422, +6 s ratio 0.0272. U8: T7/T8 now count coverage > 0.5 (was 0.15), the only
  existing-test number changed; T7 coverage 0.272 with 82.5 patches per 10 m, T8 wind 3 coverage 0.0000 and wind
  15 coverage 0.0652. Criterion 13 night/day foam luminance ratio 0.0021 (201 mask pixels).
- Lab/pictures: added `foam_close`, `checker_water` and `checker_dry` views/layouts to `waterscene.rs` (checker
  forces wind 3 m/s). Water bench 1920x1200 High over three 4 s runs: water GPU 1.0368 / 1.0816 / 1.0356 ms
  (<= 1.6 ms). 23 review pictures written to `captures/w4-W1c/`. I cannot view images, so appearance was not
  judged by me.
