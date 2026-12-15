# Diagnosis: why the models read as boxy, cardboard and cartoonish

Written 14 December 2026 from source code and documents only. No render, screenshot or mesh file was
opened during this research, so every statement about how something *looks* is either quoted from a person
who did see it, or inferred from the geometry the code constructs. Inferences are marked and listed at the
end for a vision-capable reviewer to confirm.

Two codebases are covered. "Forma" means the stealth-game modelling DSL at version 0.4.6 and the trial
scripts under its examples. "The kit" means the Kestrel Range procedural mesh library, which assembles
every prop, weapon and machine in Rust from primitive meshes.

## The five sentences

1. Both codebases build objects by joining simple solids — boxes, cylinders, extrusions of a hand-drawn
   outline — and the only softening available is a bevel of one small radius applied to a whole edge class,
   so every edge on an object catches light identically and no two forms ever blend into each other.
2. The parts are placed so that they overlap or merely touch; there is no fillet, draft angle, wall thickness
   or revealed cross-section where one part meets another, which is the single strongest "glued-on" cue.
3. Detail exists at one or two sizes only: either a big bevelled block, or a big block plus a row of identical
   small slots, with nothing at the scales in between, so the eye reads the object as a diagram of itself.
4. Surfaces carry a flat colour and a roughness number rather than baked maps, so none of the fine detail
   that a game normally *fakes* with normal, ambient-occlusion and curvature textures is present at all.
5. Nothing in the loop compares the result to a measured reference or to a render, which is why asking for
   "more detail" five times plateaus: each pass adds another primitive in the same visual language.

## What the code actually builds

### The rifle, in both systems

The forma carbine (`rifle.forma`, S1.2) is twenty-odd named parts. The upper receiver is
`box(0.27, 0.032, 0.052) | bevel(top_rim, 0.004)`. The handguard is an octagonal cylinder
(`cyl(..., segs=8)`) with rectangular slots cut through it. The Picatinny rail is a box with 42 copies of one
cut box. The lower receiver, grip, trigger guard and stock are `extrude2d` of six-to-eight-point polygons,
which means each is a flat-sided slab of constant thickness. The optic is a cylinder with its core cut out.

The kit rifle (`kit/weapons.rs`, S1.3) is the same idea with more parts: `body.bevel_box(...)` appears more
than thirty times, radii running from 0.0004 to 0.009, and the grip is a rotated bevelled box rather than a
shaped profile. The magazine is eight stacked bevelled boxes. Slots and knurling are rows of identical small
boxes.

Both therefore have: correct-ish overall dimensions, real part names, and edges that are not infinitely sharp.
Neither has a surface that changes curvature along its length. A real rifle receiver swells around the
magazine well, pinches at the grip tang and has drafted, drafted-again side walls. An extruded polygon cannot
express any of that, and a stack of boxes can only approximate it with visible steps.

### The machines

The walker (`kit/machines.rs`, S1.3) shows the pattern most clearly, and it is worth being fair about it: the
code already attempts the right things. Legs are tapered, there is a piston rod and a cylinder, a cable pipe,
bolt lines, hip pods and a lathed abdomen. The reviewer's description of "thin uniform sticks with ball
joints" is therefore somewhat behind the code (see the confirmation list). What the code still cannot do is
the thing that separates a mechanism from a toy: the hip is a cylinder stuck into a sphere, the piston is a
rod floating beside the limb rather than pinned between two clevis lugs, the foot is two cones on a sphere,
and the torso is four bevelled boxes plus a lathed bulb. There is no bearing race, no pin, no boot on the
cylinder rod, no plate overlapping another plate.

### The architecture

Buildings score better for a structural reason. A wall with a reveal, a sill and a parapet is genuinely made of
boxes; the kit's `wall_boxes` approach (S1.4) matches how those buildings are actually designed. The reviewer
still notes large flat planes, which is the texture problem below, not a modelling problem.

## The causes, ranked

Ranked by how much each one contributes to the "cardboard" read, based on what the code omits. The earlier
brief (S1.5, section 2) reached the same ranking from the rendered captures; this note reaches it from the
source, which is why the two agree.

### 1. Forms do not transition into each other

`bevel` in forma takes an edge *class* — `top_rim`, `bottom_rim`, `outer_rim`, `sharp`, `vertical`, `all` —
and one width (S1.1). The kit's `bevel_box` rounds all twelve edges of one box by one radius (S1.3,
`prims.rs`). Neither can round the junction where two separate parts meet, because that junction is not an
edge of either mesh. It is a gap or an intersection between two meshes.

That missing operation is a **fillet**: a surface that blends one face into another with a stated radius,
including across a boolean join. It is the standard tool of every CAD kernel and the main reason a machined
part looks machined. Without it, every part reads as a separate object resting on its neighbour. The Blender
manual states the underlying fact plainly: nothing real is infinitely sharp, and bevelling is how you stop it
looking that way (S4.1). A bevel on each solid is necessary but not sufficient; the joins need it too.

### 2. One radius everywhere, and it is small

Where radii do vary in the kit rifle they vary by part size, not by function: the grip's corners get 0.009 and
a slot gets 0.0004, but every corner of the grip gets the same 0.009. Real edges vary *within* one part. A
stamped receiver has a tight radius on a bent flange and a broad radius where the forging was machined. A
single radius reads as "a computer rounded this", which is precisely the cartoon cue. Forma is worse: most
parts in `rifle.forma` have no bevel at all, and the three that do use 0.004, 0.004 and 0.002.

### 3. Constant-thickness extrusions

`extrude2d` sweeps a polygon through a fixed depth (S1.1). The pistol frame, the grip, the trigger guard and
the stock are all made this way, so each is a prism: the silhouette can be sophisticated while the object is
still a slab. A grip needs to swell in the middle and narrow at the web. That requires a loft or a sweep with
a changing profile, both of which forma can actually do (`loft`, `sweep`, S1.1) and which these scripts never
use. The capability is ahead of the habit.

### 4. Detail at one scale, repeated on a grid

The rail's 42 identical cuts and the five identical handguard slots are detail, but detail with zero
variation in size, spacing irregularity or depth reads as texture on a box rather than as machining. The
kit's own greeble set (`kit/greeble.rs`: bolt, seam, louvre, hinge, conduit, gusset, access panel) is the
right vocabulary and is used on the machines and buildings, but the weapons use it sparingly and fall back to
raw boxes for screws and slots. The earlier brief states the rule the code should be checked against: detail
at three scales, roughly an order of magnitude apart, readable at 10 m, 3 m and 0.5 m (S1.5, section 7.6).

### 5. No boolean joining, so no revealed structure

Forma supports `cut` and `intersect` and the trial scripts do use `cut` for slots and bores. What they never
do is cut one part *with another part's volume* to create a seat, a recess or a housing that the second part
then sits in. The optic mount is a box; the optic is a cylinder placed on top of it. A mounted optic sits in
rings that wrap it. The difference is one boolean and two tori, and it is the difference between "attached"
and "assembled".

### 6. Nothing is baked

Forma exports a colour, a metallic value and a roughness value per part (S1.1). The kit assigns a material
kind and vertex colours. Neither produces a normal map, an ambient-occlusion map or a curvature map. In a
game those three maps carry all the detail smaller than the mesh: screw slots, knurling, seams, edge wear,
the darkening where two surfaces nearly touch. A mesh that is merely fine, rendered with flat materials, looks
like painted plastic under a studio light. The stealth-game pipeline already knows this — its definition of
"done" for the VX-9 requires rounded edges *baked into normals*, knurling and screws as normal detail, and
worn edges showing bare metal (S1.7) — but the forma path and the kit path both stop before that stage.

### 7. Shading is uniform

`bevel_box` computes one analytic normal per vertex and shades the whole box smoothly (S1.3). That is correct
for a rounded edge and wrong for a panel: a 2 mm bevel between two faces that meet at 90 degrees should leave
those faces flat and hard, with only the strip between them smooth. Smooth shading across a large face whose
vertex normals have been blended toward their neighbours produces exactly the soft, pillowy, injection-moulded
look. Forma defaults to the same behaviour (`smooth(angle=35)`, S1.1). The fix is face-weighted normals or an
explicit crease on edges sharper than a threshold, which the kit already implements for lathed and swept
surfaces (`shade_crease`) but not for the boxes that make up most of the rifle.

### 8. No reference is ever measured

The weapons plan prescribes a reference sheet with real dimensions as step 1 (S1.6). The mesh-kit author
recorded, in his own notes, that no such sheet existed and that weapon proportions were tuned by eye against
the preview (S1.4). Without a measured target there is nothing for "improve it" to converge on, so each pass
optimises for whatever the previous pass was criticised for and drifts.

## Why five rounds of "make it better" plateau

Each round can only add operations the tool exposes, and the agent judges success by the same render it
generated last time, with no external anchor. Three things follow.

The language has a ceiling. Forma cannot represent a variable-radius blend between two solids, and the kit
cannot either. Once every part is bevelled, slotted and coloured, the remaining gap to "realistic" lives
entirely past that ceiling. Further prompting adds more boxes. The weapons plan already records the practical
consequence: forma output was judged cartoonish and demoted to blockouts, with detail moved to Blender (S1.6).

There is no score, so there is no stop and no direction. The one quantitative check found anywhere is the
VX-9's silhouette intersection-over-union of 0.976 against its reference (S1.6). That is a good check and it
passed, and the asset was still described as boxy afterwards (S1.7, "older gaps"), because a silhouette says
nothing about edge quality, joins or surface detail. A single number that can be satisfied by a box with the
right outline will be satisfied by a box with the right outline.

The critic shares the author's blind spots. A language model asked to review code it could have written will
praise part counts and bevel usage, both of which these models already have. BlenderGym's finding is the
formal version of this observation: vision-language models do poorly at graphics tasks that are easy for a
person, and the model used to *verify* an edit is itself unreliable (S3.2). BlenderAlchemy's earlier result is
the constructive version: a generate-then-evaluate loop only helps when the evaluator sees a render and is
given an imagined reference image to compare against (S3.1). Neither system is in the loop today.

## What the professional pipeline does that these skip

| Stage | What it decides | Cost of skipping it, as seen here |
|---|---|---|
| Reference sheet | Real dimensions, materials, and photographs from several angles | Proportions drift; "improve it" has no target (cause 8) |
| Blockout | Masses and silhouette only, deliberately crude | Not skipped — and the blockout is being shipped as the final model |
| High-poly | The true surfaces: variable radii, fillets, drafted walls, fine detail | Entirely skipped; there is no model above the in-game mesh (causes 1–5) |
| Retopology | A light mesh that keeps the high-poly's silhouette | Skipped because there is no high-poly to trace |
| UV unwrap | Even texel density, seams hidden | Skipped; the kit uses box projection, forma's `unwrap` is unused in the trials |
| Bake | Normal, AO, curvature from high to low | Skipped (cause 6); this is where most perceived detail actually comes from |
| Texture | Wear driven by curvature and occlusion, per-material roughness | Replaced by one colour and one roughness per part |
| Look development | The mesh under the game's real lighting, against a reference | Replaced by a default studio preview |

The stealth-game asset pipeline (S1.7) already implements bake, texture and look development, and its written
quality bar — edges that catch light, variation on every surface, consistent detail density, nothing
intersecting — is the right bar. The gap is that the forma and kit workflows never enter that pipeline; they
stop at blockout.

## What needs confirming by someone who can see

These conclusions were drawn without viewing a single image. A reviewer with vision should check:

1. Whether the current kit walker still matches "thin sticks and ball joints", or whether the pistons, taper
   and hip pods added since the earlier captures already move it. The code suggests partial improvement.
2. Whether smooth shading on `bevel_box` actually produces the pillow look on the rifle, or whether the bevel
   segments are dense enough that it merely looks softly plastic.
3. Whether the buildings' flat planes read as flat because of missing normal detail or because the lighting
   has nothing to catch. The two demand different fixes.
4. The reviewer's overall verdict — early-2010s indie, lighting ahead of content — which this document takes
   as given and does not re-test.
