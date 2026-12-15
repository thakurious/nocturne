# Wave 2 lighting: guide notes (orchestrator, wrote the lighting code directly)

Scope: `lighting.rs`, `exposure.rs`, `passes/shadows.rs`, `passes/clusters.rs`, `shaders/{shadow_sampling,
shadow_depth,local_lights,ambient}.wgsl`, the night sky rework in `shaders/sky.wgsl`, and the night lamp rig in
`kiln_procgen/src/level/world.rs`.

## Blueprint Bin guides

## shadow-maps--google-filament (guides/realistic-lighting/shadow-maps/shadow-maps--google-filament.md)
- Used for: stable cascades in `passes/shadows.rs` (`fit_layer`, `slice_sphere`).
- Adopted: the two ideas that make cascades stable: fit each cascade to a bounding sphere of its frustum slice so its
  size does not change with camera rotation, and snap the light-space offset to the texel grid. The guide's "proposed
  minimal port" (two stable cascades, depth PCF, skip the moment-map path) set the starting scope.
- Not used: the atlas allocator, exponential variance moments, the contact-hardening search, point-light faces. All
  heavier than this GPU budget allows.
- Helpfulness: 3. It was the only guide I read in full for this work (at the start of the project, to judge the
  library). It is accurate and specific, but it describes Filament's whole system; the two ideas I used are standard.
- Counterfactual: I would have built the same sphere-fit + snapping from memory. The guide did not suggest the
  design decisions that mattered most here (a whole-level layer behind the cascades, refreshing far layers on
  alternate frames, latching the light direction, lamp shadows in the same array).

## clustered-forward-shading (both guides)
- Not opened. I wrote the froxel binning from prior knowledge and the research summary. Recorded so the count of
  guides consulted is honest: zero for clustered lighting.

## External references

## docs/references/lighting-shadows-pbr.md (research brief, read through its author's summary and section headings)
- Used for: the pre-exposure decision (physical light units overflow a 16-bit float target), the warning that golden
  hour puts flat ground at a grazing angle to the sun (which drove the normal-offset bias that grows with grazing
  angle), cluster grid sizing, capping shadow maps at 2048, and excluding the viewmodel from depth-buffer effects.
- Helpfulness: 4. It changed real decisions before code was written.
- Caveat: I did not read the full 590 lines; I worked from the five findings its author reported and my own knowledge.

## docs/references/atmosphere-clouds-desert.md
- Used for: the air-mass and optical-depth figures behind `lighting::transmittance`, via its author's summary.
- Helpfulness: 2 for lighting (the coefficients are standard).

## What no guide or brief covered
- Balancing sun, sky, moon and lamps so one exposure model works across a 24 hour cycle; the "ambient cube" used for
  cheap sky and ground-bounce lighting; choosing which lamps get shadow maps; designing a night lamp layout that reads
  well (separate coloured pools, not even floodlighting). These took most of the time.
- Finding other people's bugs through isolation: a missing 1/pi in the first ambient term and cirrus texture aliasing
  that looked like a star or TAA fault were both found by switching terms off one at a time with debug views.

## Wave 3 addendum (contact shadows, integration review)

- Contact shadows (`shaders/shadow_sampling.wgsl::contact_shadow`): no Blueprint Bin guide opened; written from prior
  knowledge (short screen-space ray to the key light against the prepass depth, per-frame dither, thickness test).
  Helpfulness of the library for this: not applicable, I did not look.
- Reviewing six agents' work: the defects that mattered (HUD text drawn as blocks because the font atlas was never
  uploaded, a mirrored S glyph, an explosion made of flat discs reported as finished) were all found by opening
  captures from the real game, not by tests, reports or guides. No guide covers "how to check that a delegated
  visual result is actually good"; that remains manual.
