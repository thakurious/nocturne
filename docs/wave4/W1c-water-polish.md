# W1c: water, third pass. Sharp view of the bed, soft foam

Read `AGENTS.md`, `docs/WAVE4.md`, `docs/wave4/W1-water.md`, `docs/wave4/W1b-water-rework.md` and
`docs/guide-notes/wave4-W1.md` (both passes) first, then the water code.
`R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## What the review of the second pass found

The second pass fixed wave height, ripples at distance, the glitter path and the foam's breakup. The orchestrator
looked at `R/captures/w4-W1b/`. Two things are now wrong:

1. **The bed seen through shallow water is smeared.** In `sea_down_t13.png`, `sea_low_t13.png` and
   `sea_horizon_t13.png` the sand under the water looks like long motion-blur streaks radiating from the camera.
   In the first pass (`R/captures/w4-W1/sea_down_t13.png`) the same bed was sharp, with clear caustic patterns.
   Cause, most likely: the refraction offset now uses the full normal including the new short ripples, so
   neighbouring pixels sample the bed at very different, stretched places.
2. **Foam looks like white paper cut-outs**: flat, uniformly white, with hard edges, both at the shore and on wave
   crests (`foam_w6.png`, `sea_horizon_t13_w15.png`, `sea_aerial_t13_w15.png`).

Fix these two. Everything else stays, and all 23 water tests keep passing.

## Files

You own: `crates/kiln_render/src/passes/water.rs`, `crates/kiln_render/src/water/**`,
`crates/kiln_render/src/shaders/water*.wgsl`, `crates/kiln_render/tests/water.rs`,
`crates/kiln_lab/src/waterscene.rs`. Nothing else may be edited. Do not change the function
`water_reflection` or the daytime sky factor in it: the lighting owner will replace them.
Other engineers are editing other files in `crates/kiln_render` right now. If the crate fails to compile in a
file that is not yours, wait 5 minutes and retry (up to 6 times).

## Task 1: refraction that keeps the bed sharp

- Compute the refraction offset from a SMOOTH normal built only from bands 0 and 1 (wavelengths of 8 m and more),
  plus band 2 at 30 percent strength. Band 3 and most of band 2 do not shift the image; instead they blur it
  slightly: add their slope variance as a small blur of the refracted sample, growing with water depth, at most
  2 pixels radius (4 taps), and none where depth is below 0.15 m.
- Limit the offset: at most `0.08 * depth` metres of sideways shift at the bed, converted to screen pixels at
  that distance, and never more than 2 percent of the screen height.
- Caustics on the bed stay as they are (they should be visible again once the smear is gone).

Tests (add to `tests/water.rs`; measure on linear HDR or with the Neutral tonemapper as the earlier tests do):

U1. Sharpness. A flat bed with a high-contrast checker pattern of 10 cm squares, under 0.5 m of water at wind
    3 m/s, seen from 4 m above at 60 degrees down, 1600x1000. Let `G` be the mean absolute difference between
    horizontally neighbouring pixels over the bed area. `G` with water is at least 55 percent of `G` without water.
    At wind 8 m/s it is at least 35 percent.
U2. No streaks. In the same picture, compute the gradient energy along the direction pointing away from the
    screen-space position below the camera (radial) and across it (tangential) over the bed area: the ratio of
    tangential to radial gradient energy with water is within 35 percent of the same ratio without water.
    (A radial smear removes radial gradients much more than tangential ones.)
U3. The offset limit holds: for 1,000 random pixels of that view, the refracted sample position is within the
    limit above of the unrefracted one (expose the offset through the debug path you already have, or compute it
    with the same function on the CPU).
U4. Still water is exact: with `wave_scale` 0 the bed pattern seen through water equals the no-water picture in
    position (the checker's edges are in the same pixels within 1 pixel).

## Task 2: foam that looks like foam

- Foam coverage is a continuous value from 0 to 1 with soft edges: its edge falls from 0.9 to 0.1 over a width of
  at least 4 cm on the surface at close range (and at least 1.5 pixels at any distance).
- Inside a foam patch the coverage varies: a cellular (bubble-like) pattern at 2 to 6 cm scale and a larger one at
  20 to 60 cm scale, both moving with the surface, so thick foam has darker gaps and thin foam breaks into lace.
- Foam is not paper white: albedo 0.75 where coverage is 1, falling to 0.5 at coverage 0.3; it is shaded by sun,
  shadow and ambient light as a rough diffuse surface (it already is), and where coverage is below 1 the water
  shows through in proportion.
- Crest foam fades over 2 to 5 seconds after it forms instead of switching off, trailing behind the crest. If
  that needs a history texture you may add one, 256 x 256 per band at most, inside your own pass.

Tests:

U5. Soft edges. In the foam view of the second pass (`foam` lab view, wind 6 m/s), read the coverage through the
    debug path: among pixels with coverage above 0.02, at least 35 percent have coverage between 0.1 and 0.9.
U6. Texture. Among pixels with coverage above 0.5, the standard deviation of final luminance is at least 10
    percent of their mean luminance, and at most 45 percent.
U7. Not paper white. At noon, the mean luminance of pixels with coverage above 0.9 is between 55 and 85 percent
    of the luminance of a white diffuse surface (albedo 1) lying flat in the same light (render one in the test).
U8. The second pass's foam tests T7 and T8 still pass, counting a pixel as foam when coverage is above 0.5.
U9. Persistence. A crest foam patch at wind 15 m/s: 1 second after the crest that made it has passed, coverage at
    that surface point is between 20 and 80 percent of its peak; after 6 seconds it is below 5 percent.

## Budget and pictures

- The `water` pass stays at or below 1.6 ms at 1920x1200 High on the same bench; report three runs.
- Pictures at 1600x1000, preset High, `--converge 16`, into `R/captures/w4-W1c/`: all 7 views at 13;
  `sea_horizon`, `sea_shore` at 18.5 and 23; `sea_horizon` and `sea_aerial` at wind 2, 8, 15; `glitter_w6.png`;
  `foam_w6.png` and `foam_w6_mask.png`; a close view of shore foam from 1.5 m above (`foam_close_w6.png`); the U1
  checker view with and without water (`checker_water.png`, `checker_dry.png`).

You probably cannot view images: say so once, never describe how a picture looks.

## Out of scope

Reflections, underwater camera, floating objects, rivers, placing water in the game level.
