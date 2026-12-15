# Guide notes: wave 2 materials (`kiln_procgen::texgen`)

Template per `docs/ARCHITECTURE.md` section 9. Area: procedural PBR texture generator (`texgen/{kit,recipes,mod}.rs`,
`examples/procgen_preview.rs`). I own this area for wave 2; `noise.rs` is a different owner's file (frozen for me),
so I did not re-audit the noise-generation guides myself — see the counterfactual note at the end of that entry.

## Blueprint Bin guides

### node-graph-materials--rodzill4-material-maker (editors-tools/node-graph-materials/...)
- Used for: `texgen/kit.rs` module doc framing only (unchanged from the previous engineer's note in
  `docs/guide-notes/procgen-terrain-materials.md`; I inherited and kept this framing, did not re-derive it).
- Adopted: nothing new this wave; the "generators -> filters -> combiners over tileable float fields" vocabulary
  the previous engineer took from it still matches the expanded toolkit (curvature, AO, EDT, flood-fill, slope
  blur, streak, scatter-cluster, height-blend are all just more filters/combiners/generators in the same shape).
- Not used / wrong / missing: still a GLSL-codegen compiler guide (template substitution, scope-keyed dedup);
  contains zero material recipes. Nothing in it describes curvature, cavity, distance transforms, clustering,
  gravity flow or any of the operators the task actually needed (those came entirely from
  `docs/references/materials-terrain-modelling.md`, see below).
- Helpfulness: 1 (unchanged from the previous rating; confirmed a mental model I already had, gave nothing
  material-specific).
- Counterfactual: identical toolkit shape without it; I would have organized `kit.rs` the same way regardless.

### node-graph-materials--mrdoob-three-js (editors-tools/node-graph-materials/...)
- Used for: nothing. Read in full (104 lines) to check for recipe content since it's the second guide in this
  technique folder and the brief asked me to read both.
- Adopted: nothing. It documents three.js's TSL (Typed Shader Language) dual-backend (WGSL/GLSL) codegen: typed
  node records, stage analysis order (fragment then vertex then compute), uniform/texture binding layout,
  alpha-test wiring, cost bounds for the compiler pass. All of this is about compiling a node graph to a *GPU
  shader*; this toolkit evaluates everything eagerly on the CPU at startup and emits plain RGBA8 textures, so
  there is no shader to generate and no stage-dependency analysis to do.
- Not used / wrong / missing: no colour ranges, no weathering, no noise, no PBR value guidance of any kind — it is
  purely a compiler-construction document for a different problem than mine.
- Helpfulness: 0 (not misleading, just off-target for CPU texture synthesis; would be a 4-5 for someone building
  an in-engine node-graph material *editor*, which this game does not have).
- Counterfactual: identical result without it.

### texture-atlas-packing--teamhypersomnia-rectpack2d (editors-tools/texture-atlas-packing/...)
- Used for: nothing. Read in full (87 lines) per the brief's "skim" instruction.
- Adopted: nothing. It's a guillotine rectangle-packing algorithm (free-space list, backward scan, orientation
  choice, binary-search bin sizing) for packing sprites/glyphs into one atlas.
- Not used / wrong / missing: `kiln_procgen::texgen` does not atlas anything — every material is a separate
  full-size `TextureData` (albedo/normal/ORM), uploaded into the renderer's own shared 2D array texture
  (`kiln_render::create_material`, a different owner's concern). There is no 2D bin-packing problem on my side at
  all; this would matter for a UI icon atlas or a decal atlas (section 5.5 of the materials brief mentions a decal
  atlas for wave 3), neither of which I built this wave.
- Helpfulness: 0 for this task (0 is "useless", not "wrong"; the algorithm looks solid, just not applicable here).
- Counterfactual: identical result without it; if a decal atlas gets built later this is a reasonable guide to
  revisit then.

### noise-generation--auburn-fastnoiselite / ...progressive-and-independent-warping (generate-levels/noise-generation/...)
- Used for: nothing directly this wave; `noise.rs` is owned by a different agent and is read-only for me
  (`WAVE2.md` / my brief: "noise.rs ... read-only for you"). Every operator I added in `kit.rs` (curvature, AO,
  EDT, flood-fill, slope blur, directional warp, streak, scatter-cluster, height-blend, gain curve) is built on
  top of the existing `pfbm2/pnoise2/pworley2/pwarp2` primitives rather than on anything from these guides
  directly.
- Adopted: nothing new. I rely on the previous engineer's existing ratings in
  `docs/guide-notes/procgen-terrain-materials.md` (3 and 2 respectively) rather than re-reading and re-rating the
  same guides against code I don't own; re-auditing someone else's frozen dependency would not produce a more
  honest number than their own first-hand account.
- Not used / wrong / missing: n/a (deferring to the existing entries).
- Helpfulness: not re-rated (see above); the previous engineer's ratings stand.
- Counterfactual: n/a.

## External references

### docs/references/materials-terrain-modelling.md (the implementation brief for this task)
- Used for: essentially everything. Section 3 (operator library) is directly implemented as new `kit.rs`
  functions: `distance_transform` (O-EDT, via jump flooding), `Field::ao_horizon` (O-AO), `Field::curvature` /
  `convex_mask` / `concave_mask` (O-CURV), `gate` (O-GATE), `flood_fill` (O-FLOODFILL), `Field::slope_blur`
  (O-SLOPEBLUR), `Field::warp_dir` (O-WARP), `streak` (O-STREAK), `scatter_clusters` + `stamp_blob`
  (O-SCATTER-CLUSTER / O-STAMP), `height_blend` (O-HEIGHTBLEND), `Field::coverage_threshold` / `hist_scan`
  (O-HISTSCAN), `Field::gain` (O-BIASGAIN), `Field::aniso_blur`. Section 4's recipes drove the rewritten
  `concrete`, `corrugated`, `painted`, `rusted`, `rock`, `packed_dirt`, `desert_rock`, `wood_crate`/`wood_plank`
  (new `wood_rings` cathedral-arch/knot generator), `canvas`, `plastic_red`, `asphalt`. Section 4.0's value table
  anchored the colour fixes (plastic_red desaturated from a cartoon red to a muted brick-red; the global
  `weather()` macro fix). The "height first, derive everything" principle (3.0) is now literally the structure of
  every rewritten recipe. The nested-threshold paint-chip recipe (3.0 point 5, 4.2) fixed D1/D4 directly.
- Adopted: nested loss-field thresholds via `coverage_threshold` (my own addition to make "t1/t2" stable across
  seeds, since the brief specifies coverage targets in prose — "4-12% for a used machine" — but not a mechanism
  to hit them deterministically); the O-GATE formula and floor term exactly as given; the O-EDT bevel/dilation
  formulas; the O-STREAK two-pass-for-seamless-wrap trick exactly as described (3.4); the rust colour ramp stops
  from 4.3 point 5 verbatim; the wood ring/pith/knot geometry from 4.6 (my `wood_rings` function follows its
  formula almost exactly, including the smooth-min knot distortion from S19c as the brief relays it).
- Not used / wrong / missing: a few of the brief's own suggested numbers needed real correction once rendered,
  which the brief itself flags as likely ("our judgement", "the engineer should test") — recorded honestly because
  the brief asked to validate by looking at captures, not just trust the prose:
  - The O-GATE example parameters (`[a,b]` 0.45..0.7, period "3..5") plus a mild domain warp, used verbatim for
    `corrugated`'s chip clustering, produced a *worse* defect than the one it was supposed to fix: a single,
    obviously-repeating "butterfly" landmark across the tile, because a low-count coherent-noise field (period
    5-6) multiplied against a periodic rib mask is itself highly recognisable. Fix: raise the warp amplitude to
    near a full lattice cell (not the "0.03..0.08 of tile" suggested for O-WARP on mask *edges* — the *generator*
    feeding O-GATE needed much heavier warp than that), and blend two decorrelated octave groups at co-prime
    periods, matching the same "D5 2x2 repeat" lesson from section 3.7 but for a clustering mask rather than a
    macro colour layer. The brief doesn't call this out explicitly for O-GATE; I'm adding it as a corollary.
  - The rust-bloom radius guidance ("r0 1 to 40 mm") combined with per-chip O-FLOODFILL sizing, taken at face
    value, flooded most of the tile with rust on the first pass (a `corrugated_steel` render at ~35-40% rust
    coverage against a stated "used machine" target of single-digit percent). The fix was tightening both the
    bloom radius (down to roughly 1-9 px at 1024, not tens of mm translated literally) and the O-STREAK decay
    (0.985 as given produces a ~67 px trail at 1024, which merges many small independent chips into one mass;
    0.95 reads as individual rust runs instead). This is a case where the brief's own physical units (mm) didn't
    translate cleanly to texel units at our tile scale without a tuning pass against an actual render — exactly
    the caution the brief gives in its own section 10.3 ("measure instead").
  - Section 3.1's O-AO horizon formula is implemented as given (`Field::ao_horizon`) and unit-tested, but I did
    not end up using it in any shipped recipe this wave — the existing cheaper `cavity()` (a blur-and-subtract
    cavity proxy) was enough for every material I rewrote, and the per-texel cost of true horizon AO (D×S taps)
    was not worth paying inside the 10 s/31-material budget for the materials I had time to improve. Recorded
    as a real operator, available, but not yet load-bearing.
- Helpfulness: 5. This is the only source that gave concrete, implementable mechanisms (not just descriptions)
  for the exact failures named in the task (D1-D14), with formulas precise enough to code directly, and it was
  honest about its own uncertain bits (the "(our judgement)" tags), which is exactly where I found the numbers
  needing correction above.
- Counterfactual: without it I would have reached for ad-hoc "more noise octaves" fixes (which is what the
  pre-wave-2 code already was) rather than the height-first / derived-mask architecture; the result would likely
  still read as procedural, just with higher-frequency noise.

### docs/ARCHITECTURE.md section 1 ("Visual fidelity bar") and section 9 (guide-notes template)
- Used for: the explicit "no saturated primary colours" and 50-240 sRGB value-range rules, cross-checked against
  the brief's own anchored value table; drove the `plastic_red` desaturation and the `albedo_luminance_sane` /
  `metallic_and_roughness_plausible` test assertions (pre-existing tests I extended, not new ones). The guide-note
  template structure here is what this file follows.
- Helpfulness: 4 (short, load-bearing, no corrections needed).
