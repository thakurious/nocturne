# W1b: water, second pass. Fine ripples, sun glitter, real wave height, foam

Read `AGENTS.md`, `docs/WAVE4.md`, `docs/wave4/W1-water.md` and `docs/guide-notes/wave4-W1.md` first, then the
first pass's code: `crates/kiln_render/src/water/*.rs`, `crates/kiln_render/src/passes/water.rs`,
`crates/kiln_render/src/shaders/water.wgsl`, `water_bands.wgsl`, `crates/kiln_lab/src/waterscene.rs`,
`crates/kiln_render/tests/water.rs`. `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## What the review of the first pass found

The first pass (W1) met its numeric criteria and its time budget (1.3 ms). The orchestrator looked at its
pictures (`R/captures/w4-W1/`). Depth colour, refraction and the calm pond are good. These are not:

1. **The sea looks like silk.** Only broad, smooth swells are visible. There are no small ripples anywhere, at any
   wind speed, so the surface reads as a slow oily sheet. Likely cause: each band keeps the N waves with the
   most energy, and energy falls steeply with wavenumber, so every band holds only waves near its LONG end; the
   short end of each band, and nearly all of band 3, is empty.
2. **No sun glitter.** There is no bright, broken reflection path toward the sun. Base roughness is a fixed 0.02.
3. **A wind of 15 m/s looks almost like 2 m/s.** At 15 m/s the significant wave height is 4.8 m; from an eye
   1.7 m above the shore the sea should tower. In `sea_horizon_t13_w15.png` it is a gentle swell.
4. **Shore foam is a thin chalk line**, drawn as a few curved strokes, with no breakup.
5. View `sea_low` is blocked by a cylinder standing in front of the camera.

Fix these. Keep everything the first pass got right, and keep all 14 existing water tests passing (if a fix
legitimately changes an expected number, change only that number and list it).

## Files

You own the same files as W1: `crates/kiln_render/src/passes/water.rs`, `crates/kiln_render/src/water/**`,
`crates/kiln_render/src/shaders/water*.wgsl`, `crates/kiln_render/tests/water.rs`,
`crates/kiln_lab/src/waterscene.rs`. No shared-file edits are needed or allowed this time. The lighting owner is
editing other files in `crates/kiln_render` at the same time: do not touch them, and if the crate fails to compile
in a file that is not yours, wait 5 minutes and retry (up to 6 times).

Leave these alone, they are the lighting owner's to resolve: the "calibrated analytic dome x 2.83" daytime sky
factor in `water_reflection`, cloud shadow cost, reflections of scene objects in the water.

## Task 1: waves across the whole spectrum

- Within each band, split the wavelength range into 4 sub-ranges equal in the logarithm of wavelength. Give each
  sub-range a quarter of the band's waves. Within a sub-range choose integer pairs `(m, n)` by spectrum energy as
  now, but never two pairs with the same direction within 5 degrees and the same wavelength within 5 percent.
- Amplitudes conserve energy per sub-range: the waves of a sub-range together carry the spectrum's variance for
  that sub-range (`sum(a^2 / 2)` = integral of the directional spectrum over the sub-range's wavenumbers and all
  directions), so no sub-range is empty or over-full. The single global rescale to the target `Hs` stays.
- Report the global rescale factor at wind 3, 8 and 15 m/s (a factor far from 1 means the spectrum constants are off).
- Waves shorter than 0.25 m cannot be represented. Their effect on reflections is roughness: set the surface's
  base roughness from the slope variance that is NOT represented, using the measured sea-surface law of Cox and
  Munk for total slope variance, `mss_total = 0.003 + 0.00512 * U` with `U` the wind speed in m/s:
  `mss_missing = max(mss_total * wave_scale^2 - sum of slope_variance of the 4 bands (scaled), 0)` and
  `alpha^2 = clamp(0.0004 + mss_missing, 0.0004, 0.09)`, where `alpha` is the GGX roughness-squared parameter used
  by `d_ggx`. Compute it on the CPU per body and pass it in the body uniform.

Tests (add to `tests/water.rs`):

T1. For wind 3, 8, 15 m/s: every one of the 16 sub-ranges holds at least 2 waves with non-zero amplitude.
T2. For each band, `slope_variance(band)` is within 20 percent of the integral of `k^2 * S(k)` over that band,
    computed numerically from the same spectrum and multiplied by the square of the global rescale factor.
T3. The sum of the four bands' slope variance plus `mss_missing` is within 10 percent of the Cox and Munk total
    whenever the bands alone are below it; and `mss_missing` is 0 when they are above it.
T4. Wave height really reaches the picture. Render the open sea at wind 15 m/s, `wave_scale` 1, camera 30 m above
    the still level looking straight down at a 200 x 200 m area far from any shore. Read back depth, reconstruct
    the world height of every water pixel. The standard deviation of that height is within 20 percent of
    `Hs / 4`, and it matches the standard deviation of `WaveSet::height_at` over the same area within 10 percent.
    If it does not, find where the displacement is lost (mesh band filter, `wave_scale`, depth attenuation, the
    lab's `--set wind`) and fix it. Report what you found.

## Task 2: sun glitter

With Task 1 done the glitter should appear by itself from `d_ggx` with the per-pixel normals. Verify it:

T5. Sun elevation 20 degrees (find the time of day that gives it and say which), wind 6 m/s, camera 3 m above the
    sea looking toward the sun's compass direction with the horizon at 40 percent of the screen height from the
    top. Among water pixels within 10 degrees of the sun's azimuth: the 99.5th percentile of luminance is at
    least 6 times the median. Among water pixels more than 50 degrees of azimuth away from the sun: the 99.5th
    percentile is at most 2.5 times the median. Measure on linear HDR values, not on the tone-mapped image.
T6. Stability: the same view rendered at two consecutive frames 1/60 s apart, after 30 warm-up frames, has a mean
    absolute luminance difference over water pixels below 12 percent of the mean luminance (glitter may sparkle
    but the image must not boil).

## Task 3: shore foam

- Shore foam is drawn only on water whose depth is between 0 and 0.35 m. It is broken into lace by a noise
  pattern that moves with the waves and drifts toward the shore; its width grows with local wave height; a thin
  line of denser foam sits at the waterline itself.
T7. On the lab beach (slope about 1 in 12) at wind 6 m/s, seen from 8 m above looking down at the waterline: in the
    strip of water where depth is between 0.02 and 0.30 m, foam covers between 25 and 70 percent of pixels (use
    the `KILN_WATER_DEBUG_FOAM` mask), and foam forms at least 12 separate connected patches per 10 m of shoreline.
T8. Foam coverage is below 1 percent where depth is above 1.5 m at wind 3 m/s (calm sea has no white caps), and
    crest foam covers between 1 and 12 percent of deep-water pixels at wind 15 m/s.

## Task 4: small fixes

- Move the `sea_low` view so nothing stands within 6 m in front of the camera.
- Pond at night: at 5 points of the pond bed, the luminance seen through the water must not exceed the luminance
  of the same pixel rendered with no water by more than 10 percent (water does not create light). Add this as
  test T9 at `--time-of-day 23`; if it fails, find which term adds light and fix it.

## Budget and pictures

- The `water` pass stays at or below 1.6 ms at 1920x1200 High on the same bench as before; report three runs.
- Pictures at 1600x1000, preset High, into `R/captures/w4-W1b/`: all 7 views at 13; `sea_horizon`, `sea_low`,
  `sea_shore`, `pond_lamp` at 18.5 and 23; `sea_horizon` and `sea_aerial` at wind 2, 8, 15; the T5 glitter view as
  `glitter_w6.png`; the T7 view as `foam_w6.png` plus its foam mask `foam_w6_mask.png`.
  Capture with `--converge 16` (or the option that renders extra frames before saving: see `--help`), so clouds
  and anti-aliasing have settled.

You probably cannot view images: say so once, never describe how a picture looks.

## Out of scope

Reflections of objects, underwater camera, floating objects, rivers, placing water in the game level.
