# Guide notes: mesh kit + level layout (kiln_procgen: meshkit/**, level/**)

Scope reminder: most of this work (hard-surface kit modelling in code, bevelled primitives, crease-angle shading, weapon and
enemy assemblies, collider authoring, LODs, vertex AO, preview rasteriser) has **no guide in the library**. The six guides
below were all opened and read in full; they cover only the layout / scatter / vegetation edges of the job.

## building-generation--syomus-proceduraltoolkit (guides/generate-levels/building-generation/building-generation--syomus-proceduraltoolkit.md)
- Used for: only the idea of "a wall is a run of modules with openings" -> `wall_boxes` in `meshkit/kit/arch.rs` (splits a wall span into
  full-height columns, sills and lintels around openings; bunker door + window slits are built from it). The guide's own contract
  (clockwise footprint polygon, knapsack of 2.5/3 m bays, 2.5 m floors, 1.8x2 m entrance, flat/hip/gable roofs from a straight skeleton)
  was not used.
- Adopted: nothing numeric. I cross-checked my door (1.5 x 2.35 m) and window slit sizes against its 1.8 x 2 entrance / 0.5 m window margins and
  decided they do not transfer: these are residential multi-storey facades, ours are 0.5 m thick concrete bunkers with 0.37 m shooting slits.
- Not used / wrong / missing: no concrete walls with thickness, no colliders, no roof parapets, no stairs, no hollow interiors (all things
  the brief asked for). The footprint-driven idea is the right shape for a generic building generator, but our site has 3 hand-authored bunker
  types, so a generator would have cost more than it saved. The guide never says anything about gameplay-scale constraints (player step 0.35 m,
  doorway 1.0 x 2.1 m).
- Helpfulness: 1
- Counterfactual: I would have written exactly the same `wall_boxes` helper from first principles (it is 25 lines); the result would be identical.

## building-generation--probabletrain-mapgenerator (guides/generate-levels/building-generation/building-generation--probabletrain-mapgenerator.md)
- Used for: nothing in code. Read for "setback inset of a parcel then subdivide" and "street graph -> faces". Our compound is a designed plan
  (ring road + 4 spurs + named areas), not an organic city, so no parcel extraction was needed. The ring/spur road ribbons in
  `level/world.rs::build_roads` are plain offset strips along polylines.
- Adopted: the habit of reserving a setback/margin around footprints before filling (keep-out margin 2 m in `level/nature.rs::blocked`), which is
  a generic idea rather than something from this guide in particular.
- Not used / wrong / missing: the guide is entirely 2D (extruded prisms with flat tops), the output is STL-ish prisms with no windows, doors,
  walls or colliders; many sentences describe quirks of the upstream TypeScript (coordinate rounding, whole-stage fallbacks) rather than a
  reusable mechanism.
- Helpfulness: 0 to 1 (I rate 1 because it at least confirmed that parcel extraction is the wrong tool here)
- Counterfactual: same road ribbons, same keep-out logic.

## city-town-generation--bridge-mind-leonida (guides/generate-levels/city-town-generation/city-town-generation--bridge-mind-leonida.md)
- Used for: (1) the idea of landmark exclusion buffers: every area has a keep-out zone (`level/nature.rs::keepout`) so rubble, trees and boulders never
  land on pads, roads or buildings; the guide's 3 m buffer is close to my 2 m margin. (2) The industrial-lot "containers on a 13.5 x 3.6 pitch"
  hint: I used a similar pitch idea for the container yard rows (6.06 m containers, ~0.7 m end gaps, 3.4 to 5.2 m lanes between rows)
  in `level/world.rs::container_yard`. (3) Road strips trimmed at junctions: the idea shows in how spurs start on the ring and pylons skip
  junction slots.
- Adopted: keep-out-before-scatter ordering; per-district palettes (container colour variants); seed-forked RNG per phase (I fork nothing yet but
  everything draws from one seeded `Rng` in a fixed order, which gives determinism).
- Not used / wrong / missing: block detection from axis-aligned road lines, district styles, tower podiums and vacancy rules (a city generator) are irrelevant
  to a 200 m weapons range. The acceptance case numbers are specific to its fixture.
- Helpfulness: 2
- Counterfactual: I would still have zoned areas and excluded scatter from them; the container pitch would have come from the ISO footprint (6.06 x 2.44 m) plus a forklift lane.

## dungeon-generation--broguece-broguece (guides/generate-levels/dungeon-generation/dungeon-generation--broguece-broguece.md)
- Used for: thinking only. I used "chokepoint / gate with a pocket behind it" language when laying out the container yard (open-ended container as a tunnel
  connecting two lanes, staggered rows so lanes dead-end into cover) and the range (dividers create three one-way lanes). No code was derived.
- Adopted: nothing concrete. The test `doorways_are_walkable` (a 1.0 x 2.1 m probe must pass every bunker door and the container tunnel) is the spiritual
  equivalent of its "verify reachability with the gate open/closed" step.
- Not used / wrong / missing: all of the mechanism is a 2D tile-grid flood-fill with machine/vault blueprints; we have continuous 3D space and no key/lock
  gameplay. Nothing about open-world cover layout, sightlines or encounter spaces.
- Helpfulness: 1
- Counterfactual: identical layout; this guide did not change a single coordinate.

## procedural-tree-growth--samg-coder-procthreetree (guides/vegetation/procedural-tree-growth/procedural-tree-growth--samg-coder-procthreetree.md)
- Used for: `meshkit/kit/nature.rs::Grow::branch` (dead desert trees). Adopted exactly: children attach along the *parent curve* at
  u = (i + 0.5 + 0.32 j) / count with signed random j (my version squeezes u into 0.12..0.95), azimuth advances by the golden angle 2.39996 rad
  plus jitter, perpendicular axes from tangent x non-parallel reference, parent-transported frames along each limb, tapered radii, fewer sides on thin limbs,
  separate bark batch from foliage (shrubs are a different mesh with vertex alpha as wind weight).
- Not used / wrong / missing: development-based growth gating (rank = fract(0.7548776 i) <= 0.22 + 1.6 development) and the structure vs leaf random-stream split
  (seed + 893) were not implemented: our trees are dead and static. No leaf cards by brief. The guide is short and gives no radii, branch counts or angles for a
  *dead desert* look; I tuned droop, breakage (25 percent of branches cut to half length), root flare and bend amount by eye with the preview.
- Helpfulness: 3 (short but it contained the one concrete recipe I used verbatim; the golden-angle + attachment-parameter detail avoids the "comb" look)
- Counterfactual: I would have done recursive branching with random azimuth and a per-level length ratio. It would have looked clumpier and I would likely have tapered per-segment instead of per limb.

## procedural-scatter--hungryproton-scatter (guides/vegetation/procedural-scatter/procedural-scatter--hungryproton-scatter.md)
- Used for: placement strategy in `level/nature.rs` (boulders, pebbles, shrubs, trees via the sibling's `scatter::poisson_disc*`). I did not re-implement
  Poisson sampling (it lives in scatter.rs, owned by the terrain engineer, who read the same guide).
- Adopted: variable minimum distance as a function of position (radius_at closure: tighter toward cliffs and seeded outcrops, forbidden in keep-out zones),
  separate passes with different spacing for different object classes (three pebble passes to get thousands of instances because one pass saturates), and the
  "validate containment after any relaxation" warning, which is why I did not use relaxation.
- Not used / wrong / missing: GPU relaxation pass, 3D volumetric sampling, transform bases and domain wrappers. The "known hazards" section (stride aliasing, startup hang) is
  about the upstream GDScript, not our Rust. Nothing on density maps driven by terrain slope or curvature (that would have been the useful part).
- Helpfulness: 2
- Counterfactual: same dart-throwing with a grid; I had the same idea from standard Bridson sampling.

## Needed but covered by no guide
- Hard-surface kit modelling: bevelled box topology with smooth shading across the bevel, crease-angle normal splitting, metric UVs, tangent derivation,
  lathe / sweep / extrude primitives, kitbash greebles (bolts, seams, louvres, hinges, conduits). A guide on "bevel + weighted/crease normals + modular kit conventions"
  would have saved the most iteration time.
- Real-world dimension reference sheet (ISO container castings and lashing, Jersey barrier profile, 55-gallon drum, pallet board spacing, rifle rail pitch).
- Collider authoring from visual meshes (inscribed boxes for rocks, cylinder approximation by 4 rotated boxes, stair collider per step, sloped slab for ramps) and how to test it.
- LOD generation from the same procedural code (detail level parameter) vs mesh decimation; vertex-cluster decimation for merged world-space meshes.
- Cheap baked AO (BVH hemisphere rays into vertex alpha) and weathering by vertex colour.
- Weapon viewmodel and enemy robot design (proportions, silhouette, layered armour with visible mechanics) and first-person camera placement constraints.
- Level composition for FPS first-frame / sightline design; encounter space design for sandbox play.
