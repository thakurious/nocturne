# Modelling framework

A stage-gated workflow for producing game models that do not read as boxes. It assumes the diagnosis in
[DIAGNOSIS.md](DIAGNOSIS.md): the failure is skipped pipeline stages, not insufficient effort inside one stage.
Each stage below has inputs, actions, tools and a measurable exit test. A stage that fails its test is repeated
or the asset changes pipeline; it is never "improved" by adding more of the same primitives.

Terms used throughout:

- **Primary, secondary, tertiary** detail: forms at three sizes, each roughly three to ten times smaller than
  the one above. For a rifle, primary is receiver, barrel and stock; secondary is the handguard, optic and
  magazine; tertiary is screws, slots and selector. An object with detail at only one size reads as a diagram.
- **Bevel**: rounding applied to an edge of a single solid. **Fillet**: a blend surface between two faces that
  may belong to solids that were joined by a boolean. Bevels stop razor edges; fillets stop the glued-on look.
- **High-poly**: the detailed model, built to be baked from, never shipped. **Low-poly**: the model that ships,
  carrying the high-poly's detail in textures.
- **Texel density**: how many texture pixels cover one metre of surface. Inconsistent density is why one prop
  looks sharp and its neighbour looks muddy.
- A **gate** is a check with a number attached. Subjective checks are allowed but must be done by a
  vision-capable reviewer against the rubric, not by the agent that built the model.

## Choosing the pipeline

Answer these in order.

1. **Must the asset be generated from code at runtime, with variation per seed?** Use pipeline C (code-driven
   kit). Nothing else applies: an imported mesh cannot change shape per seed. Accept its quality ceiling and
   spend effort on the stages it *can* do, which are bevels, fillets via a CAD kernel, bakes and detail scales.
2. **Is the asset a repeating surface rather than an object** — ground, a wall finish, concrete, rusted steel?
   That is a material, not a model. Use the height-first material recipes in
   `docs/references/materials-terrain-modelling.md`. Do not sculpt it.
3. **Is there a CC0 scan of this exact mundane thing** — a folding chair, a pallet, a barrel, a rock, a plant?
   Use pipeline D. Photogrammetry of a real object beats a modelled imitation of it, and it is free.
4. **Is the asset seen closer than about two metres, or held in the player's hands?** Use pipeline A. This is
   the only route that produces fillets, variable radii and baked detail. It costs the most.
5. **Everything else** — background props, small mechanisms, debris — use pipeline B.

| Asset class | Pipeline | Why |
|---|---|---|
| Held weapon, hero prop, anything at arm's length | A — CAD high-poly, bake, texture | Close viewing punishes every missing fillet |
| Machine, vehicle, robot seen at 2–15 m | A for the hero, B for the rest | Silhouette and mechanisms matter more than surfaces |
| Building, modular kit | C for the modules, trim sheets from B | Buildings are genuinely box-based; detail goes in textures and greebles |
| Crate, barrel, pallet, tyre, barrier | D if a scan exists, else C | Mundane props should be real or cheap, not hero-modelled |
| Rock, cliff piece, dead tree | C with the fracture and growth recipes in the materials brief, section 8 | Procedural variation is the point |
| Character, creature | D for the base body, A for the clothing and kit | See the character research; do not generate bodies with image-to-3D |

## Pipeline A — CAD high-poly, then bake

For assets the player looks at closely. This is the pipeline that fixes the rifle.

**Stage A0, reference.** Collect orthographic photographs or scale drawings from front, side and top, plus
three measured dimensions (overall length, one diameter, one small feature such as a rail pitch or a screw
size). Write them into a text sheet: every dimension in millimetres, every material named, the three detail
scales stated with target sizes. Tools: web sources, the manufacturer's published drawings, a text file.
Gate: the sheet exists, names at least eight dimensions, and cites where each came from. No modelling begins
without it.

**Stage A1, blockout.** Masses only, correct dimensions, no detail. A box per primary form is right here.
Tools: forma or the kit, whichever the project already uses. Gate: every primary dimension is within 5% of
the sheet, checked numerically from the mesh bounds. Silhouette comparison against the reference is a vision
check, not a gate.

**Stage A2, high-poly.** Rebuild each part in a CAD kernel so that faces are real surfaces: extruded or lofted
profiles, revolved barrels, and a fillet of a stated radius on every edge where two faces meet, including
edges created by booleans. Vary the radius by function — a forged edge, a machined edge and a stamped edge are
three different numbers, and the sheet says which. Cut seats and recesses so that parts sit *in* each other
rather than on each other. Keep every moving part as its own solid. Tools: build123d or CadQuery, both on
Open CASCADE, both CPU-only and comfortable in Python (S2.28, S2.29). Export STEP for the high-poly and a
tessellated mesh for baking. Gate, all numeric: no edge between two faces meeting at more than 50 degrees
lacks a fillet; at least three distinct fillet radii are used; radii span at least a 4:1 ratio; every part
listed in the sheet exists as its own solid; the assembly's bounding box matches A1 within 2%.

**Stage A3, low-poly.** Trace the high-poly with a mesh that keeps its silhouette and its material boundaries
but drops the fillet geometry. For a held weapon, budget 30–40k triangles as the weapons plan already
specifies. Tools: Blender, scripted through the MCP connection, with `meshoptimizer` for the final reduction
(S2.32). Gate: triangle count inside budget, all material seams preserved, silhouette deviation from the
high-poly below 1% of the bounding box (numeric: sample both meshes along view rays).

**Stage A4, UV and bake.** Unwrap the low-poly at a target texel density — 1024 texels per metre for a held
weapon, 512 for a prop at two metres, 256 for background. Bake normal, ambient occlusion, curvature and
thickness from the high-poly onto the low-poly. Tools: Blender's baker, or `xatlas` for the unwrap (S2.33).
Gate: texel density varies by less than 2:1 across the mesh; the normal map is not flat (its variance exceeds
a small threshold); curvature has both positive and negative values, proving edges and cavities both baked.

**Stage A5, texture.** Build colour and roughness from the baked maps, not from hand painting. Edge wear comes
from convex curvature, dirt from occlusion, and each material zone (steel, anodised aluminium, polymer,
rubber) gets its own albedo and roughness range taken from the measured-values table in the materials brief,
section 4.0. Tools: the existing bake-and-compose scripts, or Blender nodes. Gate: albedo means sit inside the
documented ranges per material; roughness varies by at least 0.3 within each material zone; no material is a
single flat colour.

**Stage A6, look development.** Render the asset under the game's actual lighting, at the distance it is seen,
next to the reference. Score it with the rubric. Tools: the project's own renderer, judged by a vision-capable
reviewer. Gate: rubric score at or above the bar set for that asset class, and no single category below 2.

## Pipeline B — generated base, then cleanup

For background props and machines where pipeline A's cost is not justified. Accept that the result will be
good at gameplay distance and soft up close.

**Stage B0, reference image.** One clean image of the object on a plain background, ideally orthographic or
three-quarter, at the proportions in the dimension sheet. Generate it with an image model if no photograph
exists, but fix its proportions against the sheet before continuing. Gate: the image shows the object alone,
with the major parts distinguishable.

**Stage B1, generation.** Run an image-to-3D model on a cloud GPU. Preferred, in order: TRELLIS.2 for combined
mesh and PBR texture (S2.1, MIT, needs an NVIDIA GPU with 24 GB, so a Colab L4 or A100); PartCrafter when the
object should come apart into parts (S2.13, MIT). Both are licence-clean. Do not use Hunyuan3D: its licence
excludes the EU, UK and South Korea for the output itself (S2.5). Gate: the mesh is watertight or its holes
are intentional, the part count is at least 1, and the bounding box matches the sheet within 10%.

**Stage B2, cleanup.** Decimate to budget with `meshoptimizer`, generate UVs with `xatlas`, and rebake the
generated texture onto the reduced mesh so the detail survives decimation. Delete floating fragments. Gate:
triangle budget met, texel density within 2:1, no fragment smaller than 1% of the bounding box left behind.

**Stage B3, review.** Render and score. If the silhouette or the part separation is wrong, regenerate from a
better image rather than hand-editing; these meshes have no structure worth editing. If only the surface is
wrong, fix it in A5's texturing instead. Gate: as A6, with the bar set one point lower than pipeline A.

## Pipeline C — code-driven kit

For anything that must vary per seed or exist in large numbers: buildings, props, rocks, vegetation, and the
Kestrel Range kit as it stands. The kit already has the right primitives. The changes, in descending order of
visual effect:

**C1, variable radii.** `bevel_box` takes one radius. Extend it to take a radius per edge group, or call it
only for edges that should be rounded and keep structural edges sharp. State the radii in the generator as
named constants (`forged = 0.004`, `machined = 0.001`, `stamped = 0.0006`) so they are reviewable. Gate: each
hero assembly uses at least three named radii spanning 4:1.

**C2, creases.** Run the kit's existing `shade_crease` over box-built assemblies so faces larger than the bevel
stay flat-shaded while the bevel strip stays smooth. Gate: no face bigger than 20 mm on a side carries smooth
normals blended from a neighbour more than 40 degrees away.

**C3, profiles instead of stacks.** Replace the rifle grip, stock and handguard stacks of boxes with swept or
lofted profiles, which `prims.rs` already supports (`sweep`, `lathe`, `extrude`). A grip is one swept profile
with a changing scale, not six boxes. Gate: no primary form is built from more than two stacked boxes.

**C4, seats.** Where a part meets another, add a recess or ring so the join reads as a bearing. For the walker
this means a clevis and pin at the knee, a boot on the piston rod, and a foot pad instead of cones. The
materials brief, section 7.6, already specifies these; this stage is that section made into a gate. Gate: every
joint has a part wider than the limb it connects, and an actuator that touches both sides.

**C5, three scales.** Check each generator against the three-scale rule and add the missing scale, usually the
tertiary one, using `kit/greeble.rs` rather than raw boxes. Gate: each assembly contains geometry at three
sizes differing by at least 3:1.

**C6, bakes where it counts.** For the few kit assets seen up close (the held rifle above all), export the mesh
and run A4 and A5 on it. Bakes help a boxy mesh less than they help a good one, so do C1–C5 first. Gate: as A4
and A5.

A CAD kernel inside the kit is the larger option: generate the hero parts with build123d at build time and
import the tessellation. That gives real fillets, which C1–C5 only approximate. It is worth it for weapons and
not worth it for crates.

**Blender-authored variant.** A kit asset that does not need to vary per seed at run time can be authored in
Blender instead of in the Rust kit, following `blender-claude-skill` (TOOLS.md, agent tooling; SOURCES S2.40):
write its breakdown table first, block out and compare against the reference, add secondary and tertiary
geometry with `detail_kit.py`, run `assembly.audit()` until it reports nothing, then export glTF and import
through `kiln_asset`. The gates C1 to C5 apply unchanged, and the audit joins them: no floating part, no
coplanar overlap, no inside-out mesh. Any agent writing Blender code for pipelines A or B follows the same
skill's scripting rules.

## Pipeline D — scanned libraries

Search Poly Haven and ambientCG before modelling any mundane prop (S4.3, S4.4; both CC0, commercial use
permitted, attribution not required). A real barrel photograph mapped onto a real scanned barrel will outrun
anything pipeline C produces and costs minutes. Gate: the scan's licence file is copied next to the asset, its
scale is set so the texel density matches the scene's standard, and it is decimated to budget.

## The gates as one list

| Gate | Pass condition | Needs vision? |
|---|---|---|
| Reference | At least 8 cited dimensions and named materials | No |
| Blockout scale | Primary dimensions within 5% | No |
| Fillet coverage | Every edge over 50 degrees filleted; at least 3 radii; 4:1 span | No |
| Detail scales | Geometry present at 3 sizes, each at least 3x the next | No |
| Part separation | Every moving part is its own solid; joints wider than their limbs | No |
| Triangle budget | Inside the stated range | No |
| Texel density | Within 2:1 across the mesh | No |
| Bake content | Normal-map variance above threshold; curvature has both signs | No |
| Material ranges | Albedo and roughness inside the measured table | No |
| Silhouette | Deviation from reference below the stated fraction | Yes, or numeric ray sampling |
| Rubric score | At or above the class bar, nothing below 2 | Yes |

The numeric gates are defined precisely in [RUBRIC.md](RUBRIC.md). An agent with no vision can run every row
except the last two, and can run the silhouette row if it computes the ray sampling rather than eyeballing it.

## When a gate fails

- A **numeric gate** fails: fix the specific number. Do not restyle the asset.
- The **rubric** fails in silhouette or proportions: the reference was weak or ignored. Return to A0 or B0.
- The **rubric** fails in edges and joins while the mesh is all boxes: the asset is in the wrong pipeline.
  Move it from C to A rather than bevelling harder.
- The **rubric** fails only in surface and wear: the mesh is fine. Do more baking and texturing, not more
  modelling.
- The same gate fails **twice** after targeted fixes: stop and report. Do not attempt a third pass in the same
  pipeline. This rule exists because the plateau described in the diagnosis is exactly what a third pass
  produces.

## The critique loop

Render four images per review: a clay render under the game's lighting, a wireframe or curvature view, a
close-up of one join, and the reference image at the same angle. Hand all four to a vision-capable reviewer
with the rubric and, explicitly, the instruction to compare against the reference rather than against the
previous version. BlenderAlchemy's result supports giving the reviewer an imagined target image as well as the
render (S3.1); BlenderGym's result warns that the reviewer model is itself weak, so the numeric gates carry
more weight than its opinion (S3.2).

Stop when the rubric bar is met, or when a gate has failed twice. Never stop because the reviewer said "looks
good" without scores.

## Brief template

Paste this when delegating a model to an agent, filling the brackets.

> Build the [asset] for [project] using pipeline [A/B/C/D] from `docs/modelling-framework/FRAMEWORK.md`.
> Reference: [path to the dimension sheet]. It must match these dimensions: [list]. Materials: [list], with
> values taken from the measured-ranges table. Detail at three scales: [primary sizes], [secondary], [tertiary].
> Fillet radii to use: [named list]. Triangle budget: [N]. Texel density: [N] per metre.
> Run every numeric gate in the rubric and report the numbers. Do not report done without them. If a gate
> fails twice, stop and say so instead of trying a third approach. You may not be able to see renders; if so,
> say which checks you skipped.

## What this framework deliberately does not do

It does not ask an agent to sculpt by eye, because that is the loop that plateaus. It does not use image-to-3D
output directly in a hero asset, because those meshes have no structure and poor topology. It does not treat a
passed silhouette score as evidence of quality, because the VX-9 passed one at 0.976 and was still boxy.
