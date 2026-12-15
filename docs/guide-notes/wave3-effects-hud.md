*Update, end of wave: the orchestrator added `Snapshot::wind: Vec2` and `Snapshot::day_rate: f32` to the contract*
*in response to the request below; `fx.rs` now reads `snap.wind` directly and the synthetic stand-in described in*
*the next section is gone from the code (kept here for the record of why it existed for a while).*

# Guide notes: wave 3 effects + HUD (S4)

Template from `docs/ARCHITECTURE.md` section 9. Read AFTER most of the implementation was already built from first
principles (a scheduling mistake on my part, noted honestly below): the external reference brief in particular
would have changed the font design from the start and saved a long debugging cycle.

## Blueprint Bin guides

### gpu-text-rendering--chlumsky-msdfgen (guides/ui-text/gpu-text-rendering)
- Used for: deciding between single-channel SDF and multi-channel SDF (MSDF) for the glyph atlas (`font.rs`).
- Adopted: the core idea (bake a distance field, threshold at 0.5 with a `fwidth`-sized AA band) — but I had
  already converged on that independently before reading this (it's also just the Valve 2007 SDF-text technique,
  which the external reference below documents directly and which I *did* read first). What I took specifically
  from this guide: the explicit statement that a *single*-channel SDF rounds corners, and that three channels are
  the minimum to keep sharp corners (edge coloring + median-of-3). That explains, after the fact, why my
  glyphs' corners look slightly soft at the 64 px/em source resolution (visible in `/tmp/fontatlas_full.png`
  during debugging) — expected for single-channel SDF, not a bug.
- Not used: the actual MSDF algorithm (corner coloring, per-channel true/pseudo-distance selection, median
  reconstruction). Implementing it would have meant tracking three signed distances per texel instead of one,
  classifying corners in my stroke geometry, and a median-based threshold in `ui.wgsl` — a few hours of
  additional work for a benefit (sharper corners at a size I don't actually render glyphs at: my strokes are
  rounded-cap monoline strokes by design, not sharp-cornered vector outlines, so corner rounding from a single
  channel SDF is barely distinguishable from the intentional rounding of the stroke caps themselves).
- Helpfulness: 2. Confirmed a tradeoff I'd already made for other reasons; didn't change what I built.
- Counterfactual: without it I would have built exactly the same single-channel SDF, just without being able to
  name *why* the corners are soft when someone asks.

### immediate-mode-ui--ocornut-imgui (guides/ui-text/immediate-mode-ui)
- Used for: sanity-checking `draw.rs`'s batching (`UiCmd` ranges keyed by texture+clip, vertices with pos/uv/u8x4
  colour, 32-bit indices, straight-alpha blend) against an established IMGUI renderer.
- Adopted: nothing new — `kiln_render::types::UiDrawList`/`UiCmd`/`UiVertex` and `passes/ui.rs` already existed
  (built by the render-foundation owner before my pass started) and already match this guide's "scissored draw
  list replay" pattern almost exactly (ordered commands, half-open clip rect in target pixels, texture selection
  independent of filtering, straight-alpha `Cs*As + Cd*(1-As)`). I only added the glyph/shape *producer*
  (`draw.rs`) on top of an already-correct consumer.
- Not used / not applicable: the Vulkan-specific upload/slot/fence material (inputs/assumptions section) — not
  relevant, `ui.rs` already handles buffer growth with `cargo`-idiomatic `wgpu::Queue::write_buffer`.
- Helpfulness: 1. The renderer side was already built to this pattern; I didn't design it.
- Counterfactual: no difference — I never had to make the design decisions this guide covers.

### What no Blueprint Bin guide covered
There is no particles/VFX/decals category in the library's index (`INDEX.md`'s water/sky/terrain/lighting/
"distinct look"/"render huge scenes" sections are about oceans, clouds, GI, Nanite-style LOD, TAA, not gameplay
particle systems). `docs/WAVE3.md` section 6 pointed agents at `controls-feel`, `gameplay-systems`, `camera`,
`smart-npcs`, `animate-characters`, `sound-music`, `ui-text`, `physics`, `save-replay`, `engine-core` as the
wave-3-relevant categories; of those, only `ui-text` overlaps this brief. Sparks/smoke/muzzle-flash/decal design,
CPU particle pooling, and HUD feedback timing (hit markers, damage indicators) had to come from the external
references below and my own judgement.

## External references

`docs/references/vfx-ui.md` (36 sources, written 2026-12-14 for this exact brief) is the one I should have read
end to end BEFORE writing a line of `fx.rs` or `font.rs`. I read it properly only after most of the
implementation and a long bug hunt were already done. Specific findings, compared against what I actually built:

- **Font: single SDF path for everything, not the recommended two paths.** Section 2.6 recommends "two render
  paths from the same geometry: (1) exact-size baked coverage atlas for UI body sizes (12-28 px) ... so there is
  no SDF minification limit; (2) SDF atlas ... for large, scaled ... text." I built only path (2) and used it for
  everything down to 12 px. The result was exactly the failure mode this sentence predicts: at 12 px, the
  SDF-minified `'4'` glyph's diagonal and crossbar lost enough contrast against the dominant vertical stroke that
  it read as `'1'` (found by rendering the F1 help panel and comparing the text against its source string: see
  `font.rs`'s and `hud.rs`'s comments). I fixed it by adding mip-mapping to the atlas texture
  (`kiln_render/src/passes/ui.rs::rgba_tex_mipped`) and thickening the stroke weight (`font.rs::SW`, 0.045 ->
  0.058 em), which helps but is still a single-path compromise, not the two-path design this brief called for.
  Had I read section 2.6 first, I would have built per-size analytic stroke rendering for the common HUD sizes
  (12/16/28 px) from the start and reserved the SDF path for scaled/glowing/world-space text, which is strictly
  more correct and would have avoided the whole debugging cycle (mip chain, stroke-weight tuning, and the glyph
  topology bugs below, which I only found *because* I was staring at minified text trying to diagnose the
  minification problem).
- **Decals: "own lighting for the footprint ... premultiplied blend onto HDR" (2.5) vs. what the task brief
  actually says.** The external brief recommends giving each decal its own sun+ambient+local-light shading
  before a premultiplied blend. My own task brief (not this file) says the opposite and is the one I followed:
  "They blend into colour only (no G-buffer exists), so make them read correctly under both day and night
  lighting by modulating the lit colour underneath, not by painting unlit colour." These are incompatible
  (computing fresh PBR lighting for a decal needs albedo/roughness/metallic, which genuinely does not exist at
  this stage of the pipeline, confirmed by `kiln_render/README.md` section 10: "Opaque only ... no G-buffer").
  I went with my own task brief's instruction (multiplicative modulation of the existing HDR colour — see
  `decals.wgsl`'s `fs_main` comment) since it is the one that is actually buildable here, and flag the
  disagreement rather than silently picking one.
- **Transparents after TAA (2.3) matches WAVE3's decision exactly**, including the specific reasoning ("not
  smeared by history, never ghost, no reactive mask needed") and the depth-test caveat ("jitter offset is
  invisible for soft sprites"). This is the one place reading first would have saved no time (I'd already
  implemented the same thing from WAVE2/WAVE3's decision text directly), but it's good independent confirmation
  the approach is sound and documented elsewhere (S36, FSR2's reactive-mask problem) as a real failure mode of
  the alternative (transparents before TAA) that we are deliberately avoiding.
- **Particle architecture (2.1):** CPU sim + GPU instanced billboards, no GPU compute until ~100k particles —
  matches what I built (a 4000-particle cap, well under the "100k is where compute pays off" line). The
  recommended half-resolution soft-particle layer with depth-aware upsample (for smoke/dust specifically) is
  NOT implemented: everything draws at the same resolution as the TAA output. Given the particle counts in this
  wave's scenarios stayed well under budget (measured, see the final report), I judged the added complexity
  (downsample, nearest-depth upsample composite, a second small target) not worth it yet, but it is the first
  thing to add if `transparent` ever approaches the 0.7 ms budget in the real game with many machines/explosions
  on screen at once.
- **Hit marker / kill confirm timing (S32, a search-summary-only source, low confidence):** "~50-100 ms, distinct
  headshot, larger kill confirmation." I used 180 ms / 500 ms respectively, in the same spirit (short, kill is
  longer and more prominent) but not tuned against this specific number since the source itself is flagged low
  confidence in the brief.
- **Muzzle flash (S25):** "1-2 frames on screen, sequences of 4-8 sprites, 50% optional elements." I built a
  fixed 2-frame flash plus 3 sparks, not a randomized sprite sequence. Simpler than recommended; visually
  sufficient at the distances tested, but a real asset-based flash (sprite sequence) would read better up close.
- **Explosion staging (S24/S26, Battlefront/Overwatch breakdowns, "6 groups"):** my explosion is flash + fireball
  + ground dust ring + ejected debris + lingering smoke + scorch decal — six parts, which happens to match the
  "6 groups" figure, though I built it from the task brief's own explicit list, not by counting this source.

## Addendum: the dual-path recommendation would have fully fixed this; my mitigation only partly does

After lowering the atlas source resolution (`font.rs::RES`, 64 -> 34 texels/em, so 12-28 px HUD text is much
closer to native sampling) the `'4'` legibility problem above improved, but capital `'S'` at 16 px (`"SCATTER"`
in the weapon-switch strip) still reads badly, even though it is unambiguously correct at 32 px (`"PAUSED"`).
Measuring why: at 16 px the S's own stroke half-width (`SW * size_px` = 0.058*16 ~= 0.93 px) is close to a third
of its curve radius (`CAP*0.25*size_px` ~= 2.8 px) — the "hole" inside each of the two lobes is only ~2 px
across, which is below what bilinear-sampled strokes (even SDF ones) can keep legible. This is not a bug to fix
with more debugging; it is the exact problem section 2.6 of `vfx-ui.md` names and the exact reason it recommends
a *separate* analytic-at-size rendering path for 12-28 px body text instead of minifying one shared SDF source.
A proper fix needs that second path (or, more simply, letterforms designed specifically for small sizes — many
pixel/UI fonts draw a blockier, straight-segmented S rather than a smooth curve for exactly this reason). Left
as a known limitation; flagged in the final report rather than claimed fixed.

## What no guide covered

- Server-specific numeric light units (kilocandela muzzle-flash/explosion intensities) are WAVE2/WAVE3 contract
  values, not from any guide.
- The exact `kiln_render` bind-group/pass plumbing (group 1 binding 10 for the prepass depth used by
  decals/particles occlusion, the TAA history texture needing `RENDER_ATTACHMENT` added) came from reading the
  renderer's own source, not a guide.
- Nothing covered the specific bug class I spent the most time on: a reflection matrix (determinant -1) fed to
  `Quat::from_mat3` silently producing a corrupted rotation instead of an error. No guide mentions it; it was
  found by rendering a capture and noticing speckled artifacts in the sky far from any decal.

# Rework (S4b)

The first pass (above) shipped effects that did not meet the bar: discs, sticks, white rectangles, no volume, no scorch.
This section records the rework: what was wrong, what was built, how it was verified, what each guide / reference was
worth, and what is still below the bar. All verification pictures were rendered in the real game (`kestrel --capture
spawn --script fx_...`, 1920x1200, 17.5 h / 12 h / 23 h) and opened; they are under `captures/s4b/real/` (lab demo:
`captures/s4b/fx/`).

## What was actually wrong (causes, not symptoms)

1. **Additive sprites ignored their own shape.** `particles.wgsl` returned `vec4(rgb, alpha)` into a `One, One` blend:
   the colour was added at full strength over the whole quad whatever the coverage. That alone turned every spark and
   glow into a flat rectangle and every "disc" into a hard-edged disc. (Premultiply fix + a real shape per kind.)
2. **Smoke was a fuzzy disc** with a fixed fake normal; fire was a flat orange additive disc; nothing had a lifecycle.
3. **Scorch and holes were nearly invisible or wrong.** `decals.wgsl` fed the full 32-bit decal seed into noise offsets
   (`seed * 11.0` is ~3e10: float spacing there is thousands, `fract` is 0, every noise degenerated to a constant), so the
   scorch pattern evaluated to "no darkening" and was never visible. The bullet-hole "white ring" was a rim multiplier of
   1.35 to 1.6 clamped to a hard ring. (Seed is now a 16-bit value reduced to a small offset; patterns rewritten.)
4. **The dark tufts in the sky are not particles or decals.** They are the sky's cloud layer in the lab scene
   (`kiln_lab --fx hud ... --set clouds=0` makes them vanish; the capture has no particles and no decals, transparent
   pass 0.002 ms). The real game's captures do not show them. They belong to the orchestrator's cloud pass (crumbly
   dithered fragments at Medium quality over the lab's bare plane); I did not touch it, I render lab effect captures with
   `--set clouds=0` and flag it here.
5. **Debris chips glowed** (additive), the debris did not collide with anything, smoke did not fade by age, the scorch
   lived 60 s.

## What was built

- `particles.wgsl` / `passes/particles.rs`: **volumetric sprites**. Smoke, dust and the fire body are noise-eroded sphere
  impostors: a baked 64^3 RGBA8 noise volume (R = billowy Perlin-Worley, GBA = gradient; built in 100 ms at start, no
  files) is sampled on the sphere surface at up to three scales; the stored gradient gives a real bump normal; erosion
  rises with the particle's age so edges thin out; a one-tap noise lookup toward the sun gives self-shadowing; wrap
  lighting + Henyey-Greenstein forward scatter through thin edges + ambient cube + the strongest 8 nearby point lights
  (fed straight to the shader) + one shadow-map tap for large puffs; soft depth along the sphere's chord (no hard line at
  the ground); near-camera fade. Hot puffs emit by a blackbody ramp (Tanner Helland fit; intensity ~ T^4): white-yellow
  core, orange, deep red, then black soot, in the same particle (`heat` decays exponentially).
- **Soft layer at reduced resolution**: smoke/dust/fire render into a premultiplied RGBA16F target at 1/2, 1/3 or 1/4
  resolution (chosen per frame from the projected pixel count of the puffs against a budget), then a depth-aware upsample
  composite (asymmetric weights: a texel whose block saw farther geometry would leak smoke over a silhouette; the
  tolerance follows the local depth gradient so sloping ground does not read as an edge). If even 1/4 is over budget the
  puffs that buy the least opacity per pixel are culled.
- Full-resolution hard layer: **thin streaks** (length = velocity x 1/28 s, width 4 to 8 mm, the orchestrator's 3-pixel
  minimum with energy preserved), glow dots, an **irregular lobed flash** (random lobes, white-yellow core, orange edge),
  ring, and **solid irregular debris chips** (lit, tumbling, premultiplied).
- `fx.rs` rewritten: explosion in six staged layers (flash + 330 kcd light with 45 ms decay, fireball that cools in about
  0.4 s into soot, dust ring, 50 to 200 sparks that arc and bounce once, burning fragments with distance-spaced smoke
  trails, smoke column that rises, shears with height-dependent wind and lingers 5 to 8 s, settling dust, persistent
  scorch). Barrels (strength > 1.25) burn longer and blacker with a flame source for 5.5 s. Chain reactions thin later
  blasts (blast_load LOD). Impacts per surface (concrete pale dust + dark chips, sand tall plume + grains, metal sparks +
  hot spot + wisp, wood elongated splinters + sawdust, machine/plasma). Muzzle: irregular flash, forward jets, a few
  sparks, short light, grey barrel smoke that thickens with sustained fire. Sparks/chips/trails collide with a plane
  (ground or hit surface), bounce once, then rest.
- `decals.wgsl` rewritten, patterns from a baked 256^2 noise texture: concrete crater (pale chipped zone, dark centre,
  hairline cracks), metal puncture (dark hole, narrow bare-metal burr, temper tint), wood (torn fibres), sand pit, plasma
  burn, **scorch** (ragged soot stain, darkest in the middle, radial tongues, faint scorched halo). Projectors are drawn
  back-face only (halves fragment work); scorch boxes are 0.9 m deep, not as deep as wide. All decals modulate the lit
  colour, so they hold up from noon to night.
- Capture tooling (small, additive, `crates/kestrel`): `--script NAME:T1,T2,...` captures after each tick count;
  new scripts `fx_explosion`, `fx_barrel`, `fx_concrete`, `fx_metal`, `fx_wood`, `fx_sand`, `fx_decals` (real hits where
  the sim can do it, injected presenter events otherwise: explosion, barrel, sand, decal row).

## Verification (real game)

- Explosion 8 m ahead, ages 0.03 .. 5 s at three times of day: `captures/s4b/real/explosion_{17.5,12,23}/spawn_t*.png`
  (tick numbers: event at tick 6, 60 ticks per second).
- Barrel: `captures/s4b/real/barrel_*/`. Bursts into concrete / metal crate / wood crate / sand: `concrete_*`, `metal_*`,
  `wood_*`, `sand_*` (sand is injected events on the yard slab: there is no sand under the spawn). Decal row: `decals_*`.
  Real firefight: `firefight_*`.
- Numbers (1920x1200, High, transparent pass GPU, shared machine so +-30 percent): one explosion at 8 m 0.3 to 0.8 ms
  peak (mean of 22 frames per age); `kestrel --bench --seconds 4 --preset high --set drs=0 --script fx_explosion:100000`
  mean 0.30 ms (default DRS 0.28); the scripted firefight bench (`--bench`, default script) 0.19 ms GPU mean; lab explosion at 4 m (camera almost inside the
  cloud) up to 1.3 ms; **stress, 40 simultaneous explosions: 1.6 to 2.5 ms** (was 1.4 ms with discs: more than before, over
  budget, see "still below the bar").

## Guides and references (honest 0 to 5)

### Blueprint Bin guides
- `sky-weather/volumetric-clouds` (lovisdotio/cloud-lab): **2**. The useful ideas: build a puff from several lumps joined
  by a smooth union so the interior stays continuous; carve with distorted noise, keep the broad profile before adding
  high frequency; Beer-Lambert opacity and a short march toward the light for self-shadowing. I took the last two in a
  cheap form (a single noise tap toward the sun, chord-based opacity) and the first as the Perlin-Worley blend baked into
  the noise volume. It is about 3D sky volumes ray-marched per pixel; at fill-rate budgets a smoke sprite cannot afford
  that, so most of the mechanism does not transfer.
- `sky-weather/weather-effects` (ektogamat rain): **1**. Its idea (a world-height texture so falling particles hit real
  surfaces) is exactly what sparks, chips and dust want, but needs a top-down depth capture the presenter does not have;
  I used per-effect planes from the event (ground below an explosion, the hit plane of an impact) instead. No code or
  numbers used.
- `run-fast/adaptive-render-quality`: **1**. One sentence matters ("separate pixel cost from simulation cost before
  lowering quality") and it was true here (the CPU sim of 5000 particles is negligible, the soft layer's pixels are the
  cost), but the guide is about a frame-time governor; I chose the layer's resolution analytically per frame instead.
- Other guides opened by title only (not used): `distinct-look/*`, `run-fast/gpu-radix-sort`, `generate-levels/noise-generation`
  (FastNoiseLite's warping idea, not needed once the noise was baked).

### External references (`docs/references/vfx-ui.md`)
- 2.1 / 3.1 (CPU sim + GPU billboards, half-resolution soft layer with depth-aware upsample, soft particles from prepass
  depth): **4**. The architecture I built; it said exactly where the cost would be and what the cure is.
- 3.2 (ambient cube, wrap lighting, spherical normal, HG phase with g 0.45 to 0.55, blackbody ramp T^4, CPU plume
  transmittance): **4**. The lighting model and the fire ramp are from here (Helland's fit instead of Krystek's; the CPU
  transmittance walk was replaced by the noise self-shadow tap, which costs nothing on the CPU).
- 4.4 / 4.3 / 4.1 (explosion, impact, muzzle recipe sheets with layer tables, counts, times): **4**. The staging, counts,
  sizes and lifetimes of the explosion came from the table almost line by line; I tuned them by looking.
- 3.5 (decal atlas recipes per surface): **3**. The tile descriptions (spall ring + dark core + hairline cracks; dent +
  lip + burnt tint; radial FBM soot with a blast-cleaned ring) are what I implemented, procedurally in the shader instead
  of an atlas. Its warning "decals appear in the sky at far depth" was already handled.
- 3.4 B (baked 3D smoke flipbooks with six-way light maps and motion-vector blending): **2**. Not built: baking and
  playing six-way flipbooks is a bigger system than the time allowed; the live noise impostor gets most of the volume
  look for a fraction of the memory, at a per-pixel cost.
- 3.3 (thin-line anti-aliasing, motion-blur length): **3**. Streak length = velocity x shutter and the width clamp with
  energy scaling are from here (the orchestrator's vertex-shader rule already implemented the second).
- The brief's own claim that decals can "own lighting" (2.5): not usable here (no G-buffer), as the first pass already found.

### What no guide covered
- The bugs: additive colour ignoring coverage, 32-bit seeds as noise offsets, the NaN-free-but-constant noise, bilinear
  8-bit noise gradients aliasing into 4-pixel blocks at low resolution (fixed by fading each octave out when its features
  are narrower than about 4 soft-layer pixels), cluster-light lists showing as tile-sized blocks on bright smoke (fixed by
  passing the 8 strongest lights straight to the shader), shadow-map acne on dust that sits on the ground.
- The cost model of a soft layer on this GPU: about 1 ns per soft-layer pixel (raster + blend roughly half, shading
  half), so the budget at 0.5 ms is only about 0.5 M soft pixels per frame: that is what forced the adaptive divisor.
- Decal projector cost: a deep cube drawn with both faces shaded every pixel twice; 40 big scorch decals cost 5 ms
  before back-face culling and thin boxes, 0.7 ms after.
- Exposure at night: with the lighting model's pre-exposure (about 100x at night) any local light is blinding; effect
  lights had to be much weaker and shorter than the "300+ kcd for 0.2 s" sheet value to keep smoke dark against the sky.

## Still below the bar (candid)

- **Stress case over budget**: 40 simultaneous explosions cost 1.6 to 2.5 ms (target 0.7). A single explosion plus a
  firefight is inside it (0.3 to 0.8 ms at 8 m, peak when the dust ring and column overlap, the layer dropping to 1/3 or
  1/4 resolution), but the explosion at 4 m (camera in the cloud) reaches 1.3 ms.
- **Soft layer at 1/3 to 1/4 resolution during the peak** (0.3 to 1.5 s after a blast) is visibly softer than at 1/2; edges
  against solid objects use the depth-aware upsample but a close look shows 3 to 4 pixel softness.
- **Old, large puffs look like translucent bubbles** with a lacy rim and bluish centre (sky ambient) when they have mostly
  eroded: visible high in the column 1 to 3 s after a blast (e.g. `explosion_12/spawn_t080.png`, top). Too few noise octaves
  survive at that size/resolution; a second, lower-frequency noise tile or a per-puff flipbook would fix it.
- **Smoke column continuity**: the column is a handful of big puffs plus a trickle; at 2 to 4 s it still reads as several
  blobs joined by haze, not one body. More, smaller overlapping puffs would fix it but the fill budget does not allow it.
- Fire has only the blackbody ramp and soot, no flipbook turbulence: at 0.3 to 0.5 s the fireball is a fairly uniform
  red-orange before it goes dark.
- Bullet-hole decals are physically sized (1 to 2 cm holes in 12 to 22 cm projectors) and so are 2 to 4 pixels at 8 m;
  they read as small dark dots with a hint of rim there. No decal normal-map or sheen: the metal rim cannot catch light
  differently from the paint (modulation only).
- Night: a grenade white-outs the yard for about 0.15 s (physically plausible under the fixed pre-exposure used in
  captures, harsh in a still). Sand impacts in the real level are not shot into real sand (no sand near the spawn), so
  that capture uses injected events on the yard slab; the decal on it is therefore a "sand" pattern over concrete.
- The sky's cloud-layer specks in the lab scene remain (orchestrator's pass, see cause 4).
