# Modelling framework

Why procedurally and AI-built models here read as boxy, cardboard and cartoonish, and the stage-gated workflow
that fixes it. Written 14 December 2026. Full evidence is in [DIAGNOSIS.md](DIAGNOSIS.md), the workflow in
[FRAMEWORK.md](FRAMEWORK.md), the scoring in [RUBRIC.md](RUBRIC.md), the tool survey in [TOOLS.md](TOOLS.md),
the sources in [SOURCES.md](SOURCES.md) and a concrete first trial in [PILOT.md](PILOT.md).

## The diagnosis, in brief

Both codebases build objects from boxes, cylinders and fixed-depth extrusions, then soften every edge with one
small bevel radius, so every edge catches light the same way and no form ever blends into its neighbour. Parts
overlap or merely touch instead of being filleted, seated or housed, which is the cue that reads as "glued on".
Detail exists at one size — a row of identical slots counts as one size — so the eye sees a diagram rather than
a mechanism. Surfaces carry a flat colour and a roughness value, with no baked normal, occlusion or curvature
maps, so none of the fine detail a game normally fakes is present. And because nothing compares the result
against measured dimensions or a reference render, asking for "more detail" repeatedly only adds more
primitives in the same visual language and plateaus. The full reasoning, the ranked causes, and the list of
conclusions that still need a vision-capable reviewer are in the diagnosis.

## Which pipeline for which asset

| Asset | Pipeline | Core idea |
|---|---|---|
| Held weapon, hero prop | A: CAD high-poly, then bake | Real fillets and variable radii in build123d, detail transferred to textures |
| Machine, vehicle, robot | A for the hero, B for the rest | Joints and mechanisms modelled properly; panels can be generated |
| Building, modular kit | C: the code kit | Buildings genuinely are boxes; spend effort on greebles, trim sheets and materials |
| Crate, barrel, pallet, tyre | D: a CC0 scan | A scan of the real object beats a model of it |
| Rock, cliff, dead tree | C, with the fracture and growth recipes | Variation is the point, and it is procedural |
| Character, creature | D for the body, A for clothing and kit | Do not generate bodies with image-to-3D |
| Runtime-varied geometry | C only | An imported mesh cannot change per seed |

## How to use the folder

Start with the decision rules at the top of [FRAMEWORK.md](FRAMEWORK.md) to pick a pipeline, then follow that
pipeline's stages. Each stage has a numeric exit test; an asset does not advance on the author's say-so. The
tests that need no vision at all are collected in [RUBRIC.md](RUBRIC.md), so an agent that cannot see images
can still reject bad work. When delegating a model to another agent, use the brief template at the end of the
framework. If a gate fails twice, switch pipeline or stop — do not attempt a third pass in the same one.

For any stage that scripts Blender, load the `blender-claude-skill` rules first (cloned at
`/data/modelling-tests/repos/blender-claude-skill`, entry point `blender/SKILL.md`; what it is and where it fits
is in [TOOLS.md](TOOLS.md) under agent tooling).
