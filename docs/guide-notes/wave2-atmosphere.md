# Wave 2 guide notes: atmosphere (sky, clouds, night, aerial perspective / fog)

Template per ARCHITECTURE.md section 9. Be candid; a guide that only confirmed existing knowledge gets a 1-2.

## Blueprint Bin guides

### atmospheric-scattering--bevyengine-bevy (bevyengine/bevy, Hillaire scattering LUTs)
- Used for: cross-checking my own from-scratch implementation of `shaders/sky_luts.wgsl` (transmittance, multi-
  scattering, sky-view, aerial-perspective compute passes) and `src/atmosphere.rs` against a second, independent
  description of the same Hillaire 2020 technique I built from `docs/references/atmosphere-clouds-desert.md`.
- Adopted: the "worked acceptance case" numbers (uniform-medium aerial slice math, `ln(1/2)`/`ln(7/8)`) confirmed
  my own analytic per-step integral `(S - S*ext)/sigma_t` was the right shape, independent of the research brief
  already specifying it. The pitfalls list ("bright or nonfinite multiple scattering suggests `mean(f)` near or
  above one", "aerial XY guard uses `>` rather than `>=`") made me re-check my own `one_minus_f` clamp
  (`sky_luts.wgsl` `cs_multiscatter`, already clamped to >= 0.01) and my bounds checks (I use `>=` consistently).
- Not used / wrong / missing: it stores aerial perspective as `log(radiance)` with half-float round-tripping,
  which I did not adopt (my aerial volume stores linear radiance directly in `Rgba16Float`, simpler and the
  precision was never an issue at my LUT sizes); its light-vector construction for the multi-scatter LUT clamps
  solar elevation via `μsun/sqrt(1-μsun²)` which the guide itself flags as degenerate at the poles and a
  deliberate coverage limitation -- I used the brief's direct stratified-sphere construction instead, which has
  no such limitation. It is also WESL/Bevy-specific shader plumbing (bind group indices, dispatch helper names)
  that does not transfer to this engine's preprocessor.
- Helpfulness: 3 (a solid independent-implementation cross-check and a genuinely useful pitfalls/worked-example
  section; it did not teach me the technique itself since the research brief already specified it in more detail
  tailored to this renderer, but it caught nothing wrong and reinforced that my MS-LUT clamp and bounds checks
  were the right defensive calls).
- Counterfactual: without it I would have built the same LUT pipeline from the brief alone; I would have had less
  confidence that my `safe_integral` analytic form and multi-scatter denominator clamp matched a second
  independent source, and would not have had the worked numeric example to sanity-check the aerial math by hand.

### volumetric-clouds--lovisdotio-cloud-lab (lovisdotio/cloud-lab, ellipsoid-rasterized volume clouds)
- Used for: a second reference point on the raymarch/composite side of `passes/clouds.rs` (transmittance
  `t = exp(-extinction*density*ds)`, accumulate `incoming*throughput*(1-t)`, early exit below 1% transmission).
- Adopted: nothing structural -- its generation approach (rasterize overlapping ellipsoids into a signed-distance-
  ish byte volume with a smooth union) is a completely different authoring model from the coverage-map/Perlin-
  Worley approach the research brief specifies (and that this engine's other noise, `atmo_noise.rs`, already
  shares with the sky LUTs). Mixing the two would have meant two unrelated noise pipelines for no benefit.
- Not used / wrong / missing: no coverage control, no sun-angle-dependent lighting beyond a basic light march, no
  temporal/reprojection discussion beyond "reproject or invalidate disoccluded samples" (a TODO, not a method).
  Its "worked acceptance case" (tracked 16x13 pixel region luma bounds) is a decent idea for a flicker regression
  test but is tuned to its own scene and was not portable here.
- Helpfulness: 1 (confirmed the basic raymarch-composite loop I already had from the research brief; the
  ellipsoid authoring model is a reasonable technique but not the one this job's brief or desert "fair weather
  cumulus" look called for, so it did not change anything I built).
- Counterfactual: identical code; I would not have built ellipsoid-rasterized clouds regardless, since the brief
  explicitly specifies the Nubis/HZD coverage-remap density model this engine uses instead.

### volumetric-clouds--samg-coder-solstice (SamG-Coder/solstice, cloud coverage control via rank histogram)
- Used for: nothing at implementation time (read after my own coverage remap was already written and mid-bug);
  it is directly relevant to a real bug I hit and would have prevented it had I read it first.
- Adopted: none in code (ran out of implementation budget to redo the coverage system this way), but it is the
  single most actionable guide of the five for this job, and I am recording it here as the right fix: my
  `weather_coverage`/`cloud_density` (`shaders/clouds.wgsl`) threshold the RAW noise value against
  `1 - coverage`, which is wrong whenever the noise's own distribution is not uniform (mine is not: it is
  concentrated near its mean, see the bug note in the final report) -- exactly the failure mode this guide names
  and solves with a per-texel histogram -> cumulative-distribution -> percentile-rank lookup, so a coverage
  slider maps to an actual AREA FRACTION regardless of the noise's shape. I worked around the same symptom with
  an ad hoc `sqrt(coverage) * 1.25` fudge factor instead, which is tuned to this one noise field's distribution
  and will need re-tuning if the noise recipe ever changes; the histogram approach would not.
- Not used / wrong / missing: nothing wrong found; the "tied bin" dithering note and the atomic-histogram-
  contention warning are both things to watch if this is implemented later.
- Helpfulness: 4 (named and solved, in the abstract, a real bug in my own code that I diagnosed independently
  and patched with a cruder fudge factor; I did not have the implementation time left to adopt the real fix, and
  say so plainly rather than claim I did).
- Counterfactual: without it my fudge-factor fix would be unchanged, but I would not know there is a clean,
  noise-shape-independent fix sitting a day's work away; I would likely have re-discovered a cruder version of
  the same idea (percentile thresholding) if the sparse-coverage problem recurred, just slower.

### volumetric-clouds--samg-coder-solstice--moving-cloud-shadows (SamG-Coder/solstice, baked cloud shadow map)
- Used for: nothing at implementation time (same reason as above: read after `cloud_shadow.wgsl` was already
  built as a self-contained 2D hash-noise approximation, not a sample of the real cloud density field).
- Adopted: none in code; again the right answer for a scope cut I already flagged. This guide describes exactly
  the "proper" version of `cloud_shadow.wgsl` the research brief's section 3.3.8 asks for: march the SAME density
  function used for the visible clouds toward the sun into a small camera-centred storage texture, drifting with
  wind, instead of an independent proxy noise field. Its transmission remap,
  `max(0.04, 0.7*exp(-tau) + 0.3*exp(-0.1*tau))`, is also a nicer two-term falloff (a floor plus a softer tail)
  than the single `mix(1, 0.18, ...)` threshold I used.
- Not used / wrong / missing: nothing wrong found.
- Helpfulness: 3 (a concrete, better-specified version of a feature I had to simplify under time pressure; high
  value if `cloud_shadow.wgsl` is revisited, zero value to what shipped today since I did not have time to
  rebuild it to share density sampling with `passes/clouds.rs`, which would need new cross-pass plumbing).
- Counterfactual: my `cloud_shadow.wgsl` would be unchanged; the honest gap (shadow pattern approximates, rather
  than matches, the visible clouds) is called out in the final report either way.

### weather-effects--ektogamat-threejs-conference (ektogamat/threejs-conference, GPU rain with height-capture collision)
- Used for: nothing. This is a rain-particle system (ortho height capture, collision recycle, splash sprites);
  Kestrel Range is a dry desert range with no precipitation in scope for this wave (the research brief's "dust
  and sand" effects, not rain, are the relevant weather). I read it in full per the task brief but it does not
  touch anything I own or was asked to build.
- Adopted: nothing.
- Not used / wrong / missing: out of scope, not a judgement on the guide's quality.
- Helpfulness: 0 (not because it is a bad guide -- its mechanism writeup looks careful and the worked acceptance
  case is concrete -- but because it answers a question ("how do I make rain collide with terrain") this job
  never asked; it was assigned reading, not a guide I would have reached for on my own).
- Counterfactual: identical; I would not have looked at a rain system for a sky/clouds/aerial-perspective task.

## External references

(docs/references/atmosphere-clouds-desert.md; see that file's own section 1 for the primary-source index it
already rates. These notes are about how well ITS synthesis served this specific implementation, not a re-rating
of S1-S24 individually.)

- **Helpfulness: 5.** This is the one document I actually built from; everything else above is a cross-check.
  It gave exact LUT parameterisations (half-texel mapping, sky-view quadratic latitude encode/decode, aerial
  slice distribution), the exact desert Mie-boost tuning table, the numeric validation targets I wrote
  `atmosphere.rs`'s unit tests against, and named the two biggest look risks up front (near-field haze needing a
  separate medium from the boosted base atmosphere; ozone needed for a believable dusk) -- both of which turned
  out to matter in practice (the near-field-haze warning is exactly the shape of the "everything washed white"
  bug I found and fixed, though the MAGNITUDE of that bug was a measurement/integration error on my part, not
  something the brief got wrong).
- **Adopted:** transmittance/multi-scatter/sky-view/aerial-perspective LUT sizes and update cadence (3.1.3,
  3.1.8); the exact sub-uv half-texel mapping and sky-view quadratic encode/decode (3.1.3); the desert Mie
  coefficients, ground albedo and sun `E_toa` = 128 klx (3.1.6, matching `lighting.rs`'s own constant);
  limb-darkening formula and disc energy normalisation (3.1.4); the analytic per-step scattering integral used
  throughout `sky_luts.wgsl` and `clouds.wgsl` (3.1.3, 3.3.5); the cumulus density/erosion remap model and dual-
  lobe phase (3.3.3, 3.3.5), adapted down from its 4-channel shape/weather textures to a simpler composite given
  the time budget; the star fade/footprint and twilight-via-Earth-shadow approach (3.4.1, 3.4.3); the NOAA-based
  sun/moon direction math already implemented by `lighting.rs` before I started.
- **Not used / wrong / missing:** the froxel volumetric-fog system (3.2.3 "Medium/High" tier) was cut entirely in
  favour of the analytic near-field layer plus aerial perspective, given the time remaining (documented in the
  final report as a scope cut, not a disagreement with the brief); the checkerboard+EMA temporal reprojection
  scheme for clouds (3.3.7) was replaced with a single full-quality march per frame at a fixed half-resolution,
  relying on the engine's existing post-TAA resolve for temporal smoothing instead of a dedicated history buffer
  -- a real simplification, not a refutation of the brief's approach (which is better once there is budget for
  the extra history/reprojection plumbing). The brief's own "gaps" section (5) flagged the exact numeric cloud
  profile/phase/MS constants as unverified guesses; I used them as given and did not independently re-derive
  them, so if cloud contrast/colour ever look off, re-tune there first. One load-bearing number in the brief
  turned out to need correction in practice, not because the brief was wrong but because my own port of it
  wasn't literal: the brief's `sun_term = E_sun*sun_vis*HG(g,c)` (3.2.3) is explicitly for the near-field DUST
  layer alone; I additionally let the aerial-perspective LUT's own (correctly `sigma_s`-weighted) forward-Mie
  term contribute toward the sun at the same short ranges, so the two summed to roughly double the intended
  glow -- a bug in how I combined the brief's two already-correct formulas, not an error in either formula; see
  the final report.
