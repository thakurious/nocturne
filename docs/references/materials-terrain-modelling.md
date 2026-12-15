# Procedural materials, terrain and hard-surface modelling: external references

Scope: making fully procedural content (CPU-synthesised textures, code-built meshes, generated terrain) read as real
in Kestrel Range. Written for the engineers of `kiln_procgen` (`texgen`, `meshkit`, `terrain`, `scatter`, `level`) and
the shader/terrain side of `kiln_render`. Wording is our own. Tags in square brackets point to the source index; text
marked "(our judgement)" is not from a source and should be validated by looking at captures.

Reading status legend used throughout: **READ** = fetched and read in full or in the relevant parts; **PARTLY** = read
but only the parts named; **SNIPPET** = only search-result summaries seen (nothing here is built on it alone);
**NOT READ** = could not be opened.

## 1. Source index

| id | title | author / org | year | URL | type | depth (1-5) | status | what it gives us |
|---|---|---|---|---|---|---|---|---|
| S1 | The PBR Guide, Vol 1 + 2 (combined PDF mirror) | Wes McDermott, Allegorithmic/Adobe | 2018 | https://cgvr.cs.uni-bremen.de/teaching/cg_literatur/PBR%20Guide%20-%20Wes%20McDermott,%20allegorithmic,%202018.pdf (official page: https://www.adobe.com/learn/substance-3d-designer/web/the-pbr-guide-part-2) | guide | 4 | READ PARTLY (text layer: F0, base colour, metallic, roughness rules; the swatch charts are images and were not readable) | Albedo floor/ceiling, F0 ranges, metal-map rules, rust/paint as dielectric |
| S2 | physicallybased.info materials database (API listing) | community-maintained measured-materials database | ongoing | https://api.physicallybased.info/materials , https://physicallybased.info/ | data | 3 | READ (metals, concrete, sand, rust, asphalt (fresh), tyre, paints, plastics; no wood/soil/galvanised/aged asphalt) | Measured linear base colours and IORs |
| S3 | DONTNOD physically based rendering chart | Sebastien Lagarde | 2014 | https://seblagarde.wordpress.com/2014/04/14/dontnod-physically-based-rendering-chart-for-unreal-engine-4/ | blog | 2 | READ (text only; chart is an image: only ranges obtained) | Base colour 50-243 sRGB range, metal 186-255 sRGB, roughness = Disney, GGX alpha = r^2, measuring method |
| S4 | Memo on Fresnel equations | Sebastien Lagarde | 2013 | https://seblagarde.wordpress.com/2013/04/29/memo-on-fresnel-equations/ | blog | 2 | READ | F0 formulas for dielectrics and conductors |
| S5 | Texture repetition (three techniques) | Inigo Quilez | 2015 | https://iquilezles.org/articles/texturerepetition/ | article | 4 | READ | Tile offset+mirror (4 fetches), Voronoi blend (9 fetches), index-driven offsets (2 fetches), constants |
| S6 | Practical Real-Time Hex-Tiling (JCGT 11(2)) | Morten S. Mikkelsen, Unity | 2022 | https://jcgt.org/published/0011/03/05/ (paper PDF downloaded) | paper | 5 | READ fully (incl. appendix listings) | Complete hex-tiling algorithm, constants gamma=7, beta=0.6, contrast r, normal handling |
| S7 | High-Performance By-Example Noise using a Histogram-Preserving Blending Operator | Eric Heitz, Fabrice Neyret | 2018 | https://doi.org/10.1145/3233304 ; HAL hal-01824773 | paper | 5 | NOT READ (HAL site returned an anti-bot "Access Denied"; ACM PDF not attempted). Described only through S6 and a tool page. | Background only |
| S8 | Procedural Stochastic Textures by Tiling and Blending (GPU Zen 2 ch.2) | Thomas Deliot, Eric Heitz | 2019 | https://gpuzen.blogspot.com/2019/04/gpu-zen-2-procedural-stochastic.html | chapter | 4 | NOT READ (book chapter; only the author's page and the Google Drive link were visible) | Background only (S6's code is "based on" it) |
| S9 | Blending in Detail (normal map blending) | Colin Barre-Brisebois, Stephen Hill | 2012 | https://blog.selfshadow.com/publications/blending-in-detail/ | article | 5 | READ | Exact formulas and ALU costs: linear, overlay, PD, whiteout, UDN, RNM, Unity |
| S10 | Normal Mapping for a Triplanar Shader | Ben Golus | 2017 | https://bgolus.medium.com/normal-mapping-for-a-triplanar-shader-10bf39dca05a | article | 5 | NOT READ (HTTP 403 / Cloudflare challenge on every route tried) | Replaced by S9 + S11 + S12b; the Golus swizzle form is given from our recollection and cross-checked against them |
| S11 | Triplanar normal gist (credits Golus) | stevenctl (GitHub gist) | n/d | https://gist.github.com/stevenctl/e9d5b850e8d9e3b5ea7d643f224eff8a | code snippet | 2 | READ | Swizzle `zyx / xzy / xyz`, sign flip on negative axes, smoothstep weights |
| S12 | Advanced Terrain Texture Splatting | Andrey Mishkinis | 2013 | https://www.gamedeveloper.com/programming/advanced-terrain-texture-splatting | article | 4 | READ | Height-based blend formula, depth parameter, one-fetch packing (RGB + height alpha) |
| S12b | UE5 triplanar deep dive part 2 | 80.lv | 2023 | https://80.lv/articles/ue5-triplanar-deep-dive-from-worldalignedtexture-to-high-quality-normals-part-2 | article | 2 | READ | Weighted (not unit) normal accumulation, X-sign and Y-inversion fixes |
| S13 | Large Scale Terrain Rendering (Call of Duty), with notes, Advances 2023 | Etienne (Activision) | 2023 | https://advances.realtimerendering.com/s2023/Etienne%28ATVI%29-Large%20Scale%20Terrain%20Rendering%20with%20notes%20%28Advances%202023%29.pdf | talk slides + notes | 4 | READ PARTLY (material blending, tile hiding, vista UVs, skirts, mesh tinting, decals; height-map compression parts skipped) | Shipped terrain tricks incl. per-vertex random rotation tile hiding, macro "vista" UVs, rocks blending into terrain |
| S14 | Terrain in Battlefield 3 | Mattias Widmark, DICE | 2012 | https://media.contentapi.ea.com/content/dam/eacom/frostbite/files/gdc12-terrain-in-battlefield3.pdf | talk slides | 3 | READ PARTLY (first third: raster resources, decoration) | Colour map as overlay on splatting, mask-driven decoration, procedural virtual texturing |
| S15 | Landscape and Material Pipeline of Ghost Recon Wildlands | 80.lv (Ubisoft artists) | 2017 | https://80.lv/articles/landscape-and-material-pipeline-of-ghost-recon-wildlands/ | interview | 3 | READ (the Wildlands GDC talk itself: NOT READ, GDC Vault) | Material distribution by slope/height/flow/density/deposition/curvature, 4 foreground textures + random tile, rock shader controls |
| S15b | Terrain Rendering in Far Cry 5 (Jeremy Moore, GDC 2018) | Ubisoft | 2018 | https://gdcvault.com/play/1025261 | talk | n/a | NOT READ (GDC Vault, members only; no public slides found) | none |
| S16 | GPU-Based Run-Time Procedural Placement in Horizon Zero Dawn | Jaap van Muijden, Guerrilla | 2017 | https://www.guerrilla-games.com/media/News/Files/GDC2017_VanMuijden_GPUBasedProceduralPlacementInHorizonZeroDawn.pdf | talk slides | 3 | READ (slides are terse) | World-data map list, density maps, dither-threshold discretisation, layered dithering for collisions |
| S17 | Sand shader write-up (reconstructs Journey's sand) | UWA4D blog (Chinese) | n/d | https://blog.uwa4d.com/archives/Sparkle_Journey.html | blog | 2 | READ (secondary; reconstruction, the author flags guesswork) | Four-tile steep/shallow normal blend, glitter, "ocean specular" = base shine x detail shine |
| S17b | Sand Rendering in Journey (John Edwards, GDC 2013) | thatgamecompany | 2013 | https://gdcvault.com/play/1017742 | talk | n/a | NOT READ (GDC Vault login); Alan Zucconi's series (alanzucconi.com) returned a challenge page | none |
| S18 | The physics of wind-blown sand and dust | Kok, Parteli, Michaels, Karam | 2012 | https://arxiv.org/pdf/1201.4353 | review paper | 3 | READ PARTLY (section 3: ripples and models) | Ripple mechanism, asymmetry, wavelength ~6x reptation length, transverse to wind |
| S19a-d | Domain warping; Voronoi borders; smooth minimum; distance functions | Inigo Quilez | 2002-2023 | https://iquilezles.org/articles/warp/ , /voronoilines/ , /smin/ , /distfunctions/ | articles | 4 | READ | Warp recipe, exact Voronoi-border distance (2-pass), smin variants + blend factor, SDF primitives and operators |
| S20 | Surface Simplification Using Quadric Error Metrics | Michael Garland, Paul Heckbert | 1997 | https://www.cs.cmu.edu/~garland/Papers/quadrics.pdf | paper | 5 | READ (text extracted from the PDF) | Quadric definition, optimal contraction, fallback, pair threshold t, heap, boundary preservation, normal-flip check |
| S21 | New Quadric Metric for Simplifying Meshes with Appearance Attributes | Hugues Hoppe | 1999 | https://hhoppe.com/newqem.pdf | paper | 4 | READ PARTLY (metric definition, weights, results) | Attribute-aware quadric, scale-to-unit-cube, normal weight 0.02 |
| S22 | meshoptimizer README (simplifier section) | Arseny Kapoulkine | ongoing | https://github.com/zeux/meshoptimizer | docs | 4 | READ PARTLY (first 100k of 122k chars) | Attribute weights, locking, seams, pruning, relative error semantics |
| S23 | Dual Contouring of Hermite Data | Ju, Losasso, Schaefer, Warren | 2002 | https://www.cs.wustl.edu/~taoju/research/dualContour.pdf | paper | 5 | READ PARTLY (QEF representation, singular-value truncation, manifold checks) | DC algorithm, 0.1 singular value cut-off |
| S24 | Smooth Voxel Terrain (Part 2) | Mikola Lysenko, 0fps | 2012 | https://0fps.net/2012/07/12/smooth-voxel-terrain-part-2/ | blog | 4 | READ | Marching cubes vs tetrahedra vs surface nets vs dual contouring, costs, sharp-feature limits |
| S25 | csg.js (BSP CSG) | Evan Wallace | 2011 | https://evanw.github.io/csg.js/ and source on GitHub | code + page | 4 | READ (algorithm read from source) | Plane split rules, eps 1e-5, union/subtract/intersect sequences |
| S26 | Blender manual: Weighted Normal modifier | Blender Foundation | 2.8-5.x | https://docs.blender.org/manual/en/4.3/modeling/modifiers/normals/weighted_normal.html | docs | 2 | SNIPPET (page returned 403; search summaries only) | Modes: face area / corner angle / both, weight, threshold, keep sharp |
| S27 | Context-Aware Textures | Lu, Georghiades, Glaser, Wu, Wei, Guo, Dorsey, Rushmeier (ACM TOG) | 2007 | https://graphics.cs.yale.edu/sites/default/files/p1-lu.pdf | paper | 4 | READ PARTLY (Table I survey of what drives each weathering effect; context parameter definitions) | Which geometric quantities drive rust, patina, cracks, dust, flow, lichen, drying |
| S28 | Capturing and Rendering the Appearance of Aging Materials (ch.19) | Holly Rushmeier | 2008 | https://graphics.cs.yale.edu/sites/default/files/aging_materials.pdf | book chapter | 3 | READ PARTLY (first half) | Framing: weathering is context-driven (curvature, orientation, exposure); heuristic vs predictive |
| S29 | Procedural wood textures | Liu, Marschner, Dye (Cornell) | 2015 | https://arxiv.org/pdf/1511.04224 | paper | 4 | READ PARTLY (anatomy and feature list; formulas skimmed) | Wood = rings (earlywood/latewood) + pores/vessels + rays + fibre frame; pore mask as height |
| S30 | Procedural knots for solid wood | Maria Larsson et al. (SIGGRAPH 2022) | 2022 | https://github.com/marialarsson/marialarsson.github.io/blob/main/procedural_knots.html | project page | 3 | PARTLY (abstract level only: per-strand distance fields merged by smooth-min) | Knot ring distortion idea |
| S31 | The Level Design Book, Environment Art | Level Design Book authors | ongoing | https://book.leveldesignbook.com/process/env-art | book chapter | 3 | READ | Clustering, readability, value/colour rules, art-pass order |
| S32 | Create edge damage (Substance 3D Designer tutorial) | Adobe | 2023 | https://www.adobe.com/learn/substance-3d-designer/web/create-edge-damage | tutorial | 3 | READ | Slope-blur erosion, bevel-from-distance masks, subtract blends, Edge Wear/Edge Damages nodes |
| S33 | Metal Edge Wear generator (Substance 3D Painter) | Adobe | 2024 | https://experienceleague.adobe.com/en/docs/substance-3d-painter/using/effects/generators/metal-edge-wear | tool docs | 3 | READ (first 100k chars) | Wear = curvature weight + grunge + AO masking + wear level/contrast |
| S34a | Generating painted old concrete in Substance | 80.lv (E. Tammekand) | 2019 | https://80.lv/articles/generating-painted-old-concrete-in-substance/ | interview | 2 | READ | Layer separation (inner concrete, panels, rebar, paint), blur-and-subtract paint flaking, strong warp on paint edges |
| S34b | Desirable Patina; Texturing lifelike metal with rust | 80.lv | 2023-24 | https://80.lv/articles/desirable-patina-how-to-make-realistic-rust-in-3d , https://80.lv/articles/texturing-lifelike-metal-with-rust-using-substance-3d | interviews | 1 | READ (thin: no mask drivers or numbers) | Only: rust base is a coarse pitting height whose relation to roughness is designed; gradient maps on grunge+slope blur |
| S34c | Shaping Time: aged and tarnished metal; Guide: generating concrete | 80.lv | 2023 | https://80.lv/articles/shaping-time-the-craft-of-aged-and-tarnished-metal , https://80.lv/articles/guide-generating-concrete-in-substance-designer | articles | 0 | NOT READ (first returned empty, second only links a video) | none |
| S35 | Hard surface modeling tips and tricks | 80.lv | 2019 | https://80.lv/articles/hard-surface-modeling-tips-and-tricks | article | 2 | READ | Edge-weighted bevels, convex triangulation, 3-pass detail, kitbash library, material contrast |
| S36 | Hard Surface Greeble Design: Principles | Tripo3D blog (vendor) | 2025 | https://www.tripo3d.ai/blog/explore/hd-model-hard-surface-greeble-design-principles | blog | 1 | SNIPPET (vendor blog; only the search summary) | Primary/secondary/tertiary hierarchy, "uniform greeble is the most common mistake" (treated as convention, low weight) |
| S37 | Extending Space Colonization Tree Modeling (describes Runions et al. 2007) | Patrick, Rege, Bailey | 2014 | https://www.scitepress.org/Papers/2014/46905/46905.pdf | paper | 2 | READ PARTLY (section 2.1 summary of the base algorithm; girth by tips-to-root) | Secondary description: attractors with influence and kill radii, unit branches |
| S37b | Modeling Trees with a Space Colonization Algorithm | Runions, Lane, Prusinkiewicz | 2007 | https://www.algorithmicbotany.org/papers/colonization.egwnp2007.pdf | paper | 5 | NOT READ (host not resolvable from the fetch tool; academia.edu 403) | n/a, use S37 and our recollection (flagged) |
| S38 | Substance 3D Designer node reference (Slope Blur, Curvature, AO HBAO, Flood Fill, Histogram Scan, Directional Warp...) | Adobe | ongoing | https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/substance-graphs/nodes-reference-for-substance-graphs/node-library/node-library | tool docs | 4 | NOT READ (helpx.adobe.com pages: HTTP 403). Behaviour taken from S32/S33 and search summaries (SNIPPET): Slope Blur modes min/max/blur, "samples", "intensity"; Blur-by-normal community node = 64 iterations blended at opacity 1/n | Operator behaviours reconstructed by us in section 3 (our judgement where marked) |
| S39 | A survey of aging and weathering phenomena in computer graphics | Merillou, Ghazanfarpour | 2008 | https://doi.org/10.1016/j.cag.2008.01.003 | survey | 4 | NOT READ (paywall; HAL record is a stub) | n/a; S27 Table I substitutes |
| S40 | Polycount wiki (Texel density, Normal map modeling) | Polycount | n/d | http://wiki.polycount.com/ | wiki | 3 | NOT READ (connection refused) | n/a |
| S41 | Procedural rock/cliff generation (Houdini Voronoi shatter; Hal rocks paper; sidefx forum "Building cliffs") | various | 2020-24 | https://hal.archives-ouvertes.fr/hal-02926218v2/file/2020-rocks-author.pdf ; https://www.sidefx.com/forum/topic/97042/ | paper/forum | 2 | SNIPPET (paper site returned an Anubis "Access Denied"; forum thread seen only as a summary) | Voronoi shatter + rotate chunks for ledges; noise to break silhouette |
| S42 | Algorithmic Beauty of Plants (Prusinkiewicz, Lindenmayer) | - | 1990 | http://algorithmicbotany.org/papers/#abop | book | 5 | NOT READ (host not resolvable) | n/a |
| S43 | Dorsey/Hanrahan "Modeling and rendering of metallic patinas", "Flow and changes in appearance" | - | 1996 | - | papers | 4 | NOT READ (not located in an open copy) | S27 Table I summarises what they use as drivers |
| S44 | ACI 347.3R-13 Guide to Formed Concrete Surfaces (bugholes) | ACI | 2013 | https://ascconline.org/Portals/ASCC/ACI347_3R-13-Guide-Formedoncrete-Surfaces_5-4-2017.pdf | guide | 3 | SNIPPET (not opened) | only that bugholes depend on form facing and mix; panel 0.6-1.2 m and tie spacing 0.3-0.6 m from a free-texture blog summary |

Other verification notes: Mikkelsen's JCGT page itself returned empty through the fetch tool, so the PDF was downloaded
directly and read with `pdftotext`. Several Adobe help pages 403. ISO 668/1496 container corrugation dimensions could
not be verified (only one manufacturer data sheet seen via a search summary: end wall 110 mm pitch, 45.6 mm depth,
door 106 mm pitch, 40 mm depth, 2.0 mm steel); treat all container corrugation numbers below as (our judgement).

## 2. Diagnosis: why the current materials and models read as procedural / cardboard

Each symptom was seen in the capture named; cause and fix point forward to sections 3 to 9.

| # | Symptom (capture) | Cause | Fix (section) |
|---|---|---|---|
| D1 | Rust/paint chips on `mat_corrugated_steel` are small equal-sized blobs sprinkled evenly ("polka dots"), isolated, with no relation to ribs or edges | Chips are a thresholded white-noise/dot field with independent sampling: no spatial correlation, no size distribution, no link to geometry. Real chips grow from edges, seams, ribs crests and impact points, come in clusters, have heavy-tailed sizes and nested layers (topcoat > primer > steel) | Cluster density modulation, edge-distance driven chips, nested thresholds of one warped field, power-law sizes (3.2, 3.3, 4.2) |
| D2 | Rust does not follow gravity; no vertical streaks although the corrugation is vertical and ideal for run-off | Rust is a mask, not a flow. Weathering literature drives corrosion by exposure/accessibility, orientation, curvature and flow of water [S27] | Gravity streak operator (top-down accumulation along v, interrupted by ribs), rust bloom around bare steel, wet-stain at seams (3.9, 4.2) |
| D3 | Corrugated albedo is nearly white-cream, pale and uniform; ribs only in the normal map | Albedo is flat; no cavity darkening in rib valleys, no dust, no paint-thickness variation; value too high (white paint should be ~0.6 to 0.75 not 0.9, S1 caps at 240 sRGB) | Derive albedo from height: valley dirt, crest wear, macro fade (3.2, 4.2, 4.1) |
| D4 | Normal map of steel is a perfect stripe pattern with zero breakup; concrete normal is isotropic high-frequency speckle | Normals derived from a single-frequency height, or from noise with no structure | Build a layered height (form, macro, damage, micro) then derive the normal from the sum; micro layer separate (3.1) |
| D5 | Concrete: albedo is soft cloudy blobs and the same blob arrangement shows 4 times inside one tile; seams are a thin hair-line grid; bug holes are uniform black dots; the 4 tie-hole dots are identical | Low-frequency noise sampled with an integer period that is too small; features placed on a regular lattice; no formwork logic (board marks, lift lines, cold joints), no efflorescence/staining | Non-repeating macro layer at larger scale, formwork recipe (4.1), distribution rules |
| D6 | Whole material montage: tiles are flat, mid-contrast, with similar blotchy variation; no tile has a distinct macro scale; a few are saturated (blue water, red steel, orange) | Same fbm for all materials, saturated albedos, no height-first construction | Value/saturation discipline from S1/S2 (section 4.0), per-material recipes (section 4) |
| D7 | `spawn.png` yard: one huge plain slab; expansion joints are perfect straight lines; every slab the same tone; no stains, patches, oil, tyre marks, sand drifts, weeds in cracks | Large plane with one tiling material and no unique-scale variation; no set dressing | Slab-level variation (per-slab tint, height offset, patching), decals, edge dressing (section 9), world-space grunge (section 5) |
| D8 | Cliffs: uniform orange bands, same erosion lobes repeating laterally, saturated hue, shading only from slope | Strata via altitude quantisation with the same noise; colour ramp not driven by rock type per layer; no vertical weathering (streaks, desert varnish), no talus apron, no cracks/jointing | Per-stratum hardness and colour, joint planes, varnish streaks, scree, macro colour map (section 6, 8) |
| D9 | Wood crates and plank: straight boards, clean, same grain on every board, no wear at corners; wood "weak" (engineer's note) | Grain is stripes + noise; no ring geometry, no per-board offset, no end grain, no weathering to grey | Wood recipe with distance-from-pith rings, per-board random offsets, weathered-grey layer (4.6) |
| D10 | Weapon viewmodel: black noisy "Lego" look, no value separation between parts, blue-white strip glows like a toy, rails are chunky blocks | Single dark material with high-frequency noise; no material breakup (parkerised steel vs polymer vs anodised aluminium); huge bevel steps; texel density not consistent | Material zoning per part, value hierarchy, edge-wear from vertex curvature, size-appropriate details (section 7) |
| D11 | Walker (`asm_walker.png`): toy-like. Uniform pale untextured shell, rod-like legs of constant section, sphere joints, flat slab torso, tiny cone feet, no visible actuators | Proportions (legs far thinner than torso mass), no tapering, no mechanical logic (no pistons, cables, bellows, armour shells, foot pads), all detail at one scale | Section 7.5-7.7: big/medium/small distribution, functional joints, tapered limbs, shells via SDF or lofts |
| D12 | Bunker (`bunker_12x8.png`): reads as a box with a flat lid. Thin parapet, flush openings, flat slab roof, simple stair | No wall thickness reveal, no plinth/damp course, no drip edge, no roof membrane/gutter/vent/conduit, no relief at joints | Section 7.6 kitbash rules and section 9 breakup of large planes |
| D13 | General: assets are lit but not grounded; objects sit on the yard with no contact darkening, no dirt skirt | AO is only in vertex colours baked on the mesh itself; nothing is blended into terrain | Ground-contact dirt skirt (world-space height-above-ground fade), terrain tint on bases, contact decals (5.5, 6.8) |
| D14 | Overall palette: purple-dusk lighting on dark concrete; the montage uses very different saturation scales | Albedo values not anchored to measured ranges | Section 4.0 anchored value table |

A deeper cause behind D1, D5 and D6 is architectural: the toolkit's operators today are generators, simple filters and
a global `weather()` call. Professional material authoring does the opposite: it builds a height field first,
derives curvature, AO and cavity from it, and then drives every wear layer from those derived masks plus low-frequency
"where does this happen" noise. That is what section 3 specifies.

## 3. Operator library (algorithms on float fields)

Conventions: `Field` = n x n `f32`, wrap-around (toroidal) addressing so everything stays tileable; values nominally in
[0,1] unless stated; height `H` is 0 = lowest, 1 = highest; "px" = texels. `(our judgement)` marks parameters or
algorithms we reconstructed ourselves (the Substance node docs S38 could not be read; behaviours are reconstructed from
S32, S33 and the node names). Costs are per output texel for an n x n map; at 1024^2 one pass of O(1) taps is ~1M
texel-ops, so budget by "passes", not by per-texel ns.

### 3.0 The professional structure (what to copy)

Substance-style authoring, translated [S32, S33, S27, S34a] plus our reading:

1. **Height first.** One float field `H` is the truth: base form + macro + damage + micro summed with explicit
   weights. Normal, AO, curvature, cavity, roughness modulation and several colour decisions are all DERIVED from `H`
   (or from the layer heights separately). This is what makes albedo, normal and roughness agree, which is the main
   thing that makes a procedural material "click". Today's toolkit builds albedo and normal from different fields.
2. **Layer order** (bottom to top, each layer = a height contribution + a colour/roughness contribution + a mask):
   `base form` (panels, boards, corrugation, aggregate) -> `macro variation` (large-scale tone/roughness drift, 1-5 m) ->
   `damage` (cracks, spalls, holes, dents; changes H) -> `wear` (edge chipping, scratches, polished paths; changes
   colour/roughness, slightly H) -> `dirt` (cavity grime, streaks, stains; colour/roughness) -> `dust` (fine, on
   up-facing and in lees; colour/roughness, high roughness).
3. **Masks come from derived maps** [S33]: wear = curvature (convex) x grunge, AO-masked so recessed areas are exempt;
   dirt = cavity/AO (concave) x flow; dust = up-facing x low occlusion. Every mask also gets a **spatial "where" gate**
   (low-frequency noise raised to a high power), so damage clusters rather than spreading evenly (this is what kills
   polka dots, D1).
4. **Edges are never straight or uniform**: heavy domain warp of any mask edge [S34a: "heavy warp ... strong enough to
   produce separate paint pieces"], plus slope-blur style erosion to give fractal boundaries [S32].
5. **Nested thresholds for layered coatings**: one warped noise field `N`; "topcoat gone" where `N > t1`, "primer gone" where
   `N > t2`, `t2 > t1`. The boundaries are then concentric contours, which is exactly how chipped paint looks (our
   judgement, consistent with the layer separation in S34a).
6. **Work in linear light**, mix colours in linear, store albedo as sRGB (S1 linear-space section).

### 3.1 Height-first set: derive everything from H

**O-NORMAL: normals from height.** Central differences with wrap: `dx = (H[x+1]-H[x-1])*0.5*s`, `dy` likewise,
`n = normalize(-dx, -dy, 1)` (our toolkit already has `Field::normals`). Parameter `s` = height scale in texel units
(i.e. relative height amplitude / texel size). Use a Sobel 3x3 for noisier heights (cost 8 taps). Compose layers by
summing HEIGHTS and deriving once (strongly preferred); if you must combine two normal maps, use RNM `t=(bx,by,bz+1)`,
`u=(-dx,-dy,dz)`, `r=normalize(t*dot(t,u)-u*tz)` [S9] or partial derivatives (add slopes) for lerping between materials
[S9, S6 section 2.1: blending partial derivatives equals blending heights].

**O-CURV: curvature (convexity) from height.** (our judgement; behaviour matches S33's use of a curvature map to find
edges.) `C = (Gauss_r(H) - H) / r^2 * k`, i.e. a Laplacian of a blurred height: positive on convex ridges/edges,
negative in concave valleys. Use two radii (fine r=1..2 px for chips, coarse r=6..12 px for broad wear). Normalise by
mapping `C` to 0.5 + gain*C, clamp. Then `convex = smoothstep(0.5+a, 0.5+b, C)` and `concave = smoothstep(0.5-a, 0.5-b, C)`.
Cost: 1 blur + 1 subtract (separable box x3 approximates Gauss). Existing `convexity/cavity` do this; make r a
physical size (mm per px) so wear scales with the real edge radius.

**O-AO: ambient occlusion from height (heightfield horizon AO).** For each texel, march `D=8..16` directions out to
radius `R` px in `S=6..10` steps; track the max elevation angle `a_max = atan((H[p+dir*t]-H[p]) * heightscale / (t*texel_m))`;
`AO = 1 - mean_dirs(sin(clamp(a_max,0,pi/2)))`. Cost: D*S taps (≈100 per texel; 100M taps at 1024^2: ~0.3 s on 1
core; run in rayon-free threads or at 512 then upsample). Use two radii: small R=3..6 px (micro cavity, goes into
roughness/albedo) and large R=24..48 px (valley dirt). (our judgement; matches the HBAO node's purpose, S38 NOT READ.)

**O-CAVITY.** `cav = clamp01((Gauss_r(H) - H) * k)` is what `Field::cavity` already is; the point is to use TWO radii and
combine multiplicatively with AO for dirt.

**O-EDT: distance to edge (Euclidean distance transform).** Needed for paint chipping, bevel masks, "wear near
seams", flood-fill-based per-cell effects. Algorithm: threshold mask `M` (inside=1); two-pass exact EDT
(Felzenszwalb-Huttenlocher 1D lower-envelope on rows then columns, or the 8SSEDT chamfer: forward and backward
sweeps with 5 neighbours). O(n^2), ~4 passes. Output `d` in px; convert to metres with texel size. For a tileable
field, run the sweeps with wrap (iterate twice). Bevel/"Bevel Smooth" in Designer is built from exactly this [S32:
"output modes bevel, dilation, distance"]: `bevel = smoothstep(0, maxdist, d)`; `dilation = d < maxdist`.

**O-SOBEL / edge detect**: `|grad H|`, used for scratch/edge highlights and to stop masks leaking across seams.

### 3.2 Mask generators (what drives what)

Summary table [S27 Table I for drivers; S33 for how a production generator combines them]:

| Effect | Primary drivers | Secondary | Where it should NOT appear |
|---|---|---|---|
| Edge wear / chipped paint | convex curvature (O-CURV), distance to panel edge/seam (O-EDT), contact zones (handles, step edges) | grunge breakup, AO-mask (recesses exempt, S33 "AO masking") | Deep recesses, flat centres of big panels (unless impact) |
| Grime / dirt | cavity + AO, flow accumulation, low-lying | edge proximity of seams (dirt collects in joints) | Convex raised edges (they get polished/worn) |
| Dust / sand deposit | up-facing normal (n.y), low occlusion, wind lee | height-above-ground fade | Vertical faces, underside, wet areas |
| Rain streaks / rust runs | gravity flow from sources (seams, fastener heads, top edges, holes) | rib/ridge interruption, porosity | Under overhangs unless fed by a drip |
| Rust | exposed steel (chip mask) + moisture trap (cavity, horizontal ledges, seams) + age | edges, welds, fasteners | Inside intact coating except as bloom at chip boundaries |
| Moss/lichen/stain (concrete) | north side/shade, moisture, AO | gravity | Sun-baked up faces in high desert |
| Cracks | Voronoi edges (shrinkage), stress at corners of openings, joints | slab edges | Random everywhere (cracks need origins) |

**O-GATE: clustering "where" gate.** `G = pow(smoothstep(a,b, fbm_low(seed, scale)), p)` with `p` 2..4 and a narrow
`[a,b]` (e.g. 0.45..0.7). Multiply any damage mask by `lerp(g0, 1, G)` (g0=0.05..0.2 so damage is rare but never
exactly zero outside). Different seeds per layer so rust and paint loss are correlated but not identical (correlation
via sharing a second gate). This is the single cheapest fix for D1 (our judgement).

**O-SCATTER-CLUSTER: clustered spots/chips (heavy-tailed).** Place `K` parent points by Poisson disc with density from
O-GATE; for each, draw `m ~ geometric` children within radius `rho ~ U(0.5,1.5)*parent_size`; child size
`s = s_min * (1-u)^(-1/alpha)` truncated, alpha ~ 1.2..1.8 (power-law, many tiny, few large) (our judgement). Render
as warped blobs (O-STAMP) not discs. Edge bias: multiply acceptance by `lerp(0.15, 1, smoothstep(0, e, e_dist))` inverted,
where `e_dist` = O-EDT of the panel/seam mask. This replaces `dots()`.

**O-STAMP: shape splatting.** For each of N shapes: pick centre, radius, rotation, aspect; evaluate shape field
(noisy disc: `d = |p-c|/r - amp*fbm(p*f)`; or elongated for scratches/streaks); combine with `max` (additive) or
`mul`. Run per-shape on its bounding box only: O(sum bbox area). Wrap bounding boxes toroidally. This is Substance's
"Tile Sampler / Shape Splatter" (our judgement).

**O-GRUNGE: library of fractal "grunge" masks** (our judgement): (a) fbm thresholded + slope-blurred; (b) Worley F1
cells warped; (c) clouds via domain-warped fbm [S19a: `f = fbm(p + 4*r)`, `r = (fbm(p + 4q + (1.7,9.2)), fbm(p + 4q + (8.3,2.8)))`,
`q = (fbm(p), fbm(p + (5.2,1.3)))`]; (d) "scratch field" from directional stamps (existing `scratches`). Keep 6 to 10
named grunges generated once per run at 512 and reused (resampled with random offset/rotation) by all materials; this is
how Painter/Designer users get consistent grunge (S33 "Custom Grunge").

### 3.3 Filters

**O-SLOPEBLUR (slope blur / erosion smear).** Behaviour [S32, S38 snippets]: samples an image along the slope
direction of a second grayscale field; `mode = min` eats existing bright areas (erosion), `max` smears bright areas
(dilation/streaks), `blur` average. Algorithm (our judgement, reconstructing the node): `g = grad(Slope)` (2 taps);
for i in 1..=N (N=16..32; S32 uses 32 for smooth results): `p_i = p - g * intensity * i/N`;
`acc = op(acc, Image[p_i])` where `op` = min / max / running average. Intensity in units of texture width (S32 uses 0.05 for
small detail). Cost N taps. Use for: eroded paint edges (min on the paint mask, slope = noise), flow-smeared dust, melted-
looking pitting. A cheaper trick to get "streak" smearing is the gravity operator O-STREAK below.

**O-WARP (directional warp).** `Out[p] = In[p + dir * amount * (Mask[p] - 0.5)]` (or `Mask[p]` for one-sided); dir =
(cos a, sin a). Non-uniform directional warp: `amount` itself spatially varying. Multi-directional: 4 directions
summed. Cost 1 tap. Use to bend straight mask edges (paint edges, seam lines) and to stretch noise along rust runs
(warp along v with amount from a stripe noise). (our judgement from node names; S19a gives the vector-field warp.)

**O-DWARP (domain warp for generators).** Present as `noise::warp2` (progressive/independent). Use warp amplitude as a
per-material "organic-ness" knob; S19a: stage it (fbm, then single warp, then double).

**O-BLUR variants.** Gaussian via 3 box passes; **non-uniform (variable-radius) blur**: `r(p) = r0 + k*Mask[p]`,
approximate by blending a pyramid (mip chain) with trilinear lookup in level `log2(r)`: 1 pass, 2 taps per level.
**Anisotropic/directional blur** (for brushed metal: long kernel along x, 1 px across): separable 1D box of length L.

**O-FLOODFILL (connected components + per-cell random).** Input binary mask M (e.g. thresholded noise, or Voronoi
cell borders inverted). Union-find labelling over 4/8 neighbours with wrap seams merged; for each component compute
area, centroid, bbox, an id hash. Outputs (Substance "Flood Fill" family): `random_gray[p] = hash(id)`, `bbox_size`,
`centroid_dist` (distance from texel to component centroid, normalised by component radius), `edge_dist` (O-EDT inside
each component, normalised by its max). Cost O(n^2 alpha). USES: per-panel colour drift, per-board wood offset, per-slab
height/tone offset, per-rivet random rotation, "stone-ness" for cracked-paint flakes, normalising bevels per flake so
small and large flakes both get lifted edges [S32 uses Flood Fill + Distance to exclude/vary tiles].

**O-HISTSCAN (Histogram Scan / Select).** Soft window on a field: `out = smoothstep(pos - w/2 - c, pos - w/2 + c, x) *
(1 - smoothstep(pos + w/2 - c, pos + w/2 + c, x))`, parameters `position`, `width`, `contrast` (softness). Equivalent to
a Levels pair; its value is turning a continuous noise into a controllable-area mask (fraction of the area covered =
chosen by position). Implement coverage-targeted threshold: compute the field's histogram (256 bins) once and pick
`position` so a target fraction f of texels pass ("scan to 12 percent coverage"): this keeps materials' look stable when
upstream noise statistics change (our judgement; it is what experienced Substance users do).

**O-GRADMAP (Gradient Map).** 1D LUT lookup `colour = ramp(x)` with 5 to 12 linearly-interpolated stops in LINEAR
colour; the standard way to colour height/mask fields (rust ramp, strata ramp, paint wear ramp). Existing `ramp()`. Add
a **cavity-modulated ramp**: choose between two ramps by a mask rather than lerping end colours (avoids muddy mid-tones).

**O-HEIGHTBLEND (Height Blend).** Combine materials A and B by a mask `m` and their heights `hA`, `hB` so the one that
is "higher" shows through crevices of the other [S12]. Per texel: `a_i = m_i` (opacity), `h'_i = h_i + a_i`;
`mx = max(h'_A, h'_B) - d`; `b_i = max(h'_i - mx, 0)`; `out = (c_A*b_A + c_B*b_B) / (b_A + b_B)`. `d` is the transition
band in height units (S12 example 0.2; the engineer should test 0.05..0.3 with heights in 0..1). Guard `b_A+b_B > 0`
(our addition: with d=0 both can be zero). Same weights blend heights, roughness, AO and normals' derivatives. This is the
operator for "sand fills cracks between stones", "dirt in concrete pores", "paint over rust".

**O-LEVELS / O-CONTRAST / O-BIASGAIN.** Standard; Perlin-Hoffert gain `g(x)=0.5*(2x)^k` for x<0.5, `1-0.5*(2-2x)^k`
otherwise, with `k = log(1-r)/log(0.5)` [S6 eq.5, Listing 8]; r=0.5 is identity, r>0.5 sharpens. Use it for mask contrast.

### 3.4 Flow, streaks and drips (gravity)

**O-STREAK (gravity accumulation, texture-space).** For surfaces whose texture v axis is "up" (container panels, walls,
bunker facades, drum sides), water runs along -v. Process each column top to bottom with wrap in u only (not in v for
physical streaks, but make the tile seam-free by running two passes with wrap):
```
for x in 0..n:                       // one column
  w = 0                              // water/stain load
  for y in top..bottom:
     w = w*decay + Source[x,y]       // decay 0.97..0.995 per px (length ~ 1/(1-decay))
     w = max(w - Sink[x,y], 0)       // sinks: rib crests/ledges (a drip edge stops flow), porosity
     Streak[x,y] = w
then blur horizontally with a 1..3 px kernel, modulate width by a 1D noise per column (our judgement)
```
`Source` = seams, fastener heads, top edges, holes, rust-bloom centres. This is the cheap, controllable equivalent of
the flow simulation in the literature [S27 Table I lists Dorsey et al. 1996 flow: roughness, rate and capacity of
absorption, deposit adhesion, solubility, rain, sunlight]. Result drives: dirty-water stain (darkened, low-saturation
brown), rust runs (copy of the source colour pulled down), cleaner vertical "washed" lines under gutters.
**Rib interaction (corrugated):** treat rib flanks as low `Sink` and valleys as high deposit: streaks concentrate in
valleys (water runs down valleys) and are lighter on crests.

**O-FLOWACC (height-based flow accumulation, for terrain and horizontal slabs).** D8 or D-infinity: for each texel pass
1 unit of water to the steepest lower neighbour; process texels in descending H order; accumulate; `flow = log(1+acc)`.
Output also gives deposition spots (where slope drops). Same algorithm drives terrain gullies, drains on yards, mud
patches in low areas (Horizon bakes Erosion_Flow, Erosion_Deposition and Erosion_Wear as maps [S16]; our terrain
erosion already produces flow and sediment maps).

**O-DRIPS.** A drip = a vertical streak starting at a source with width 1..3 px, length from a heavy-tailed distribution
(`L = L0 * Exp(1)`), darkening towards the start, a small bright "bead" at the end. Keep `drips()` but source positions
from seams/edges (O-EDT), not random.

### 3.5 Cracks

Three levels:
1. **Shrinkage network** (concrete, dried mud, baked asphalt): Voronoi border distance `d_edge` with the exact two-pass
   algorithm [S19b]: pass 1 find the nearest feature point in the 3x3 neighbourhood; pass 2 search the 5x5 block centred on
   that point's cell and take `min dot(0.5*(a+b), normalize(b-a))`. Border mask `crack = 1 - smoothstep(0, w, d_edge)` with
   `w` modulated by a low-frequency noise (so cracks open and close). Domain-warp the points first. Cost 34 candidate
   evaluations per texel (S19b). For tileable output, wrap cell coordinates. Important: only keep a fraction of
   borders (`keep = hash(edge) < p`) or add a **gate** so some cells stay intact.
2. **Stress cracks** (from corners of openings, along joints): a "crack walker": start at a point, heading theta; each
   step `theta += N(0, sigma)`, step 1 px, width tapers; with probability p_branch spawn a child with angle offset ±25..45
   degrees at shorter length; stop on map edge or when meeting another crack (our judgement). Draw into a mask with a
   1..3 px soft brush; depth into H (subtract) with a narrower core. O(total length).
3. **Craquelure / paint cracking**: Voronoi at small scale (cell 4..12 px), only inside the "thick paint" mask, with
   flake lift via flood-fill-based per-cell height offset (O-FLOODFILL). Paint cracking is driven by paint thickness
   and curvature (cracks along curves of constant curvature, S27).

### 3.6 Scatter and placement (texture and world)

Horizon's recipe [S16] is reusable at both scales: (1) a **density map** per layer (0..1) = logic over world maps
(height, slope, cavity, erosion wear/flow/deposition, variance maps); (2) **discretise by dithering**: a precomputed
tile of points with distinct thresholds `t in [0,1]` (even spread of thresholds, maximised 2D distance); a point
instantiates if `density(p) > t(p)`; (3) layers with the same footprint avoid collisions by **layered dithering** (each
layer owns a band of the threshold range: two values per density map, a two-sided threshold test). Cost O(points).
`Poisson-disc + density` (existing `scatter`) is the CPU equivalent; for clutter on the yard use the same density
logic with maps: distance-to-wall, distance-to-road, AO, slope, flow (section 9).

### 3.7 Tileability and periodic detail

All periodic noise must use periods that are integer cell counts AND features in separate layers must not share seeds
(D5: the visible 2x2 repetition inside one concrete tile = the macro fbm had period 2). Use macro period >= 1 tile with
non-integer-looking structure by (a) warping coordinates by a low-frequency warp before sampling; (b) building the
macro layer at the final size from several octaves where the lowest octave has period 1 (one blob per tile) not 2 or 4;
(c) offsetting different channels by large prime offsets. For truly large textures see section 5 (stochastic tiling).

### 3.8 Operators that sit at the vertex / world level (not texture space)

| Operator | Algorithm | Cost | Use |
|---|---|---|---|
| **V-AO** | Per vertex, `N=32..64` cosine-weighted rays against a BVH (existing), `ao = mean(visible)` (or with max distance for contact AO); bake to vertex colour alpha | ~50k rays per 1k verts | Contact darkening [D13] |
| **V-CURV** | Per vertex mean curvature proxy: `sum over incident edges (dihedral angle sign * edge length)/area`; convex positive. Smooth 2 iterations | O(E) | Edge wear mask at vertex resolution; combine with texture grunge in shader (wear = smoothstep(t-w,t+w, vcurv + (grunge-0.5)*amp)) [pattern of S33] |
| **V-UP** | `max(0, n.y)` combined with height-above-ground fade | free | Dust/sand overlay in shader |
| **V-GROUND** | Height of the vertex above terrain (`y - terrain(x,z)`) | O(V) | Dirt skirt at base of props; terrain tint blend (S13 skirts and mesh tinting) |
| **V-WIND-LEE** | `dot(n, -wind)` plus occlusion along the wind ray | O(V*rays) | Sand drift accumulation behind objects |

Per-vertex channels (4 floats): `AO`, `curv`, `ground`, `random` (per-part or per-island random for tint). The shader
combines them with the texture's own height/cavity channels (section 5.4).

## 4. Material recipes

### 4.0 Physically plausible values (read this before choosing any colour)

**Rules** (all from S1 unless tagged):
- Base colour of dielectrics is reflected colour only: no baked lighting, only micro-occlusion allowed, and even that obeys
  the brightness limits. Keep darkest values >= 30 sRGB (tolerant) to 50 sRGB (strict) and brightest <= 240 sRGB. S3 gives the
  same idea as a 50-243 sRGB texture range. Rationale from S1: "objects tend to be much lighter in tone than we remember":
  coal is dark but not 0; fresh snow is the practical ceiling. If albedo leaves the range, lighting looks wrong in
  every lighting condition (too-dark albedo makes surfaces vanish at golden hour; too-bright clips under the sun).
- Dielectric F0 is about 0.04 (range 0.02 to 0.05 linear, i.e. 40 to 75 sRGB) [S1, S4: `F0 = ((n-1)/(n+1))^2`; water 0.02].
  Metal/roughness shaders hard-code 0.04 for non-metals [S1], so do not try to tune F0 of concrete or sand.
- Metals: reflectance 70 to 100 percent, i.e. base colour 180 to 255 sRGB [S1; S3: 186-255]. Metallic map is binary
  (0 or 1); raw metal is 235-255 in the metallic map; intermediate values only for thin dirt/oxide transitions, and then
  the base colour must be lowered to compensate [S1].
- **Rusted metal and painted metal are dielectrics** (metallic 0): "metal that is oxidised needs to be treated as
  dielectric... the same is true for painted metal" [S1]. This is the rule our materials most often violate: a
  chipped-paint layer must flip `metallic` to 1 ONLY where clean bare steel shows, 0 for rust, primer, paint, dirt.
- Roughness is perceptual ("Disney") roughness `r`; GGX alpha = `r^2` [S3]. The roughness map is "the most creative
  map" and should tell the surface's story (handled vs neglected) [S1]; start from the normal map's features.
- Mix in linear light; the PNG albedo is sRGB. sRGB approximation `s = 1.055*l^(1/2.4) - 0.055` (our conversion of S1's
  statement that Substance uses 2.2 gamma approximations for its guide charts).

**Measured linear base colours** [S2] with our sRGB-8-bit conversion (approximate):

| Material | linear RGB [S2] | approx sRGB 8-bit | Note |
|---|---|---|---|
| Concrete (clean, light) | 0.51, 0.51, 0.51 | 189, 189, 189 | clean cast concrete; aged desert slab should be darker/warmer (below) |
| Asphalt (fresh) | 0.043, 0.041, 0.040 | 58, 57, 56 | at S1's strict floor; aged asphalt bleaches lighter |
| Sand | 0.44, 0.386, 0.231 | 177, 167, 132 | dry quartz sand |
| Rust | 0.181, 0.057, 0.017 | 118, 68, 35 | S2 value; real rust spans orange to dark brown to purple-black |
| Tyre/rubber | 0.023 | 42 | below S1's floor; use 45 to 55 in the game |
| Brick | 0.262, 0.095, 0.061 | 142, 88, 70 | reference for fired clay/sandstone reds |
| Car paint (dark) | 0.1 | 89 | dark paint ref |
| Charcoal | 0.02 | 38 | sets the practical darkest value |
| Gray card | 0.18 | 118 | middle grey check |
| Metals (base colour, linear) | iron 0.53,0.513,0.494; stainless 0.669,0.639,0.598; aluminium 0.916,0.923,0.924; zinc 0.808,0.844,0.865; brass 0.91,0.778,0.423; copper 0.932,0.623,0.522; chromium 0.654,0.685,0.701 | iron ~(192,189,185); stainless ~(214,209,203); aluminium ~(246,247,247); zinc ~(232,237,239); brass ~(246,228,177); copper ~(247,203,191) | S2 also lists a separate `specularColor`; we use the "color" column as the metal base colour (S2's column semantics were not documented in what we read) |
| Plastics | F0 0.039 (PP) to 0.053 (PUR) | n/a | dielectric F0 in the 0.04-0.05 band |

S2 does not list wood, soil, galvanised steel or aged asphalt; those are (our judgement) below.

**Value table for Kestrel Range materials** (all (our judgement), constrained by the S1/S2 bounds; sRGB 8-bit means the
mid-tone of the material before macro/dirt variation; "var" = typical +/- spread across the macro layer):

| Material | albedo mid (sRGB) | var | metallic | roughness | notes |
|---|---|---|---|---|---|
| Sun-bleached concrete (yard slab) | 150, 144, 134 | +-18 | 0 | 0.80-0.92 | warm grey, never neutral; stains 100-120 |
| Weathered bunker concrete | 128, 124, 116 | +-20 | 0 | 0.82-0.95 | darker cavity/rain streak 80-100 |
| Painted steel, faded olive/sand | olive (95,100,70), sand (160,140,100) | +-15 | 0 / 1 where bare | 0.45-0.7 (paint), 0.35-0.55 (bare steel) | pure saturated primary colours are banned; chroma <= 0.25 of max |
| Primer (red oxide) | 120, 60, 45 | +-10 | 0 | 0.6-0.75 | under topcoat |
| Rust (flake/bloom) | 118, 68, 35 / dark 70, 40, 28 / orange 150, 85, 40 | | 0 | 0.65-0.95 (rough) | rust is matte; wet-orange is the brightest |
| Galvanised/zinc | 200, 205, 208 (fresh) to 150, 152, 150 (aged, dusty) | | 1 (clean) -> 0.0-0.3 where oxidised white | 0.35-0.6 | spangle pattern: see 4.5 |
| Brushed steel / bare steel | 190, 188, 184 | | 1 | 0.25-0.45 (+ anisotropic scratches) | |
| Sandstone (strata) | ochre (150, 95, 60), cream (190, 160, 120), red (125, 70, 50), grey-brown (110, 95, 85) | | 0 | 0.85-0.95 | S2 brick (142,88,70) as the red anchor |
| Dry sand | 177, 167, 132 (S2) lowered ~10% for dust-free depth | +-12 | 0 | 0.85-0.95 | ripple crests lighter, troughs darker |
| Packed dirt | 120, 100, 78 | +-18 | 0 | 0.85-0.95 | dark wet patches 80-90 |
| Gravel | 140, 125, 105 mix, stones 90-170 | | 0 | 0.7-0.9 | per-stone colour random |
| Aged asphalt | 70, 68, 66 | +-10 | 0 | 0.8-0.9 (binder shine 0.55 on fresh) | aggregate pops 100-130 |
| Rubber | 50, 50, 50 | +-4 | 0 | 0.7-0.85 | S2 measured 42; clamp to >= 45 |
| Plastic (ABS grey/black) | 55-75 | | 0 | 0.35-0.6 (matte moulded) | F0 0.04-0.05 |
| Canvas/cloth (olive drab, tan) | olive (85,85,60), tan (150,135,100) | | 0 | 0.9-1.0 | thread-scale height, sheen at grazing |
| Wood (weathered grey) | 140, 130, 118 -> grey 105,100,95 | | 0 | 0.8-0.95 | fresh pine 185,150,105 before UV bleaching |
| Wood (painted/treated) | per paint | | 0 | 0.5-0.7 | |

**Anchoring check to automate**: a unit test that computes for each generated albedo the 1st and 99th percentile
luminance and fails outside [50, 240] sRGB (exceptions: raw metal, emissive); and one that asserts the mean luminance of
each material is inside its row (+-20 percent). This stops D6/D14.

### 4.1 Weathered concrete (bunker walls, slab, barriers)

Scale: tile 2.0 m at 1024 px = about 2 mm/px (our judgement). Layers (height first):
1. **Base form** `H0`: formwork. Boards 0.15 to 0.25 m wide (80 to 128 px): per-board vertical offset (flood-fill random
   from board id) +- 0.5 mm, per-board grain streak (anisotropic stretched noise along board length, amplitude 0.3 mm),
   board joint = 1-2 px groove with fin ("flash") where grout leaked, lift lines/cold joints every 1.2 to 2.4 m (one
   horizontal darker, slightly stepped line per tile at most). Alternatively for plywood-formed panels: panel 1.2 x 2.4 m,
   edges with fin, **tie holes** on a grid every 0.30 to 0.60 m (S44 snippet: panels 0.6-1.2 m wide, ties 0.3-0.6 m apart)
   as 25 mm round recesses with a darker plug and a short rust or damp stain running down from each (gate it:
   only 30 to 50 percent stained).
2. **Aggregate/paste**: fbm at two scales (cement paste mottling: 5 to 20 cm, amplitude low; fine sand-grain: 1 to 3 px).
   Add a sparse **aggregate** layer: Voronoi cells (2 to 10 px) thresholded, only ~8 percent of cells exposed, slightly
   lighter/darker than paste. Surface is mostly paste, with exposed aggregate only where the skin eroded (near edges, bottom).
3. **Macro variation** (colour only, 0.5 to 3 m): domain-warped fbm 3 octaves, +-10 to 18 sRGB, hue shift toward
   warm/yellow in dry areas, cool in damp; per-board tone drift from the board flood-fill id (+-4).
4. **Damage** (changes H): (a) **bug holes**: size log-normal 1 to 8 px (2 to 16 mm), cluster density gate with
   power 3 (real bugholes cluster at the top of lifts and under horizontal reinforcement), depth 1 to 4 px, darker
   cavity (S44 says frequency depends on form facing and mix: our judgement: more on the upper 1/3 of each lift);
   (b) **hairline shrinkage cracks**: 3.5(1) with 1 to 2 px width, kept for 10 to 20 percent of borders, strongly
   warped, one or two long **stress cracks** (3.5(2)) from tie holes or corners; (c) **spalls** at edges: noisy chunks
   (O-STAMP, 20 to 120 px), depth 3 to 10 px, sometimes exposing a rebar stub (dark rust, metallic 0).
5. **Wear**: edge chamfer polish is a geometry matter; texture adds hand-contact lightening near corners/handles
   (distance to edge, low weight).
6. **Dirt**: cavity + AO(R=large) multiplied into albedo (darken to 60-70 percent), grime in board joints; **rain
   streaks** with O-STREAK from the top edge, tie holes, horizontal ledges (sources); lighter "washed" channels
   adjacent. **Efflorescence**: whitish salt bloom (albedo toward 200,198,190 at 30-60 percent opacity; roughness 0.95;
   fine crystalline noise 1 px) concentrated in the lower third and around cracks and joints where water leaches
   (S: efflorescence is deposited salt where moisture carries solubles to the surface; wording from a concrete-defects
   summary, SNIPPET); gate low-frequency, power 3.
7. **Dust**: a light (5-12 percent) warm-tan veil on up-facing and in the cavity map; applied in the shader by world
   normal, not baked, so the same texture works for walls and roofs (section 5.4).
Roughness: base 0.85, +0.08 where cavity/dust, -0.12 on polished edges and wet stains, add micro variation +-0.04 from
fine noise. Metallic 0. Height channel (ORM alpha) = the whole `H` so POM shows boards, holes and cracks.
**What makes it read real:** correlated structure (stains start at ties and cracks), non-uniform bug-hole clusters, joints
that are not hairlines but small grooves with fins, tone drift per board, dirt below ledges.

### 4.2 Painted steel with chipping, primer and rust undercutting; and the container panel

Material structure (4 physical layers) [S1 for treating paint/rust as dielectric; S34a for layer separation and warp;
S32 for slope-blur erosion of masks]:

1. **Base steel**: `Hs` = rolled steel with faint orange peel + fine pits (amplitude 0.05 mm), brushed micro-scratch
   directional noise. Metallic 1, roughness 0.35-0.5, base colour iron/stainless value (S2).
2. **Primer** (red oxide or grey, 0.04-0.08 mm film): follows steel; metallic 0; matte; only visible where topcoat lost.
3. **Topcoat** (0.08-0.15 mm): the visible colour; its **thickness** `T` field = 1 - (edge proximity)*0.5 - (noise)*0.3;
   thin paint (edges, ribs crests, sharp bends) fails first. Paint adds height `+Hpaint` over steel (so lost paint creates
   a visible step edge, which is the key detail: every chip has a lifted edge catching light), and fades with sun
   (macro fade: +10..25 sRGB lighter and desaturated on up/sun-facing areas, chalking: rougher 0.7, lighter).
4. **Rust**: grows where steel is exposed and wet-trapped; see 4.3.

Damage masks (all from ONE warped noise field `N` for correct nesting, 3.0 point 5):
```
N        = fbm(seed, scale_chip) warped by O-WARP(amount 0.03..0.08 of tile)
edge_w   = 1 - smoothstep(0, e0, edge_dist_mm)      // e0 = 3..8 mm: chips hug edges/seams/crests
gate     = O-GATE(...)                              // clusters
loss     = N * (0.35 + 0.65*edge_w) * (0.25 + 0.75*gate) + impact_chips
topcoat_gone = loss > t1  (t1 chosen by O-HISTSCAN so ~4..12 percent of area is gone in a 'used' machine, 20..40 percent for a neglected one)
primer_gone  = loss > t2  (t2 = t1 + 0.08..0.15)    // nested: bare steel only in the cores of chips
```
- **Impact chips**: O-STAMP of 30 to 300 per tile at heavy-tailed sizes (many 1 to 3 mm, few 10 to 40 mm), biased to
  waist-height zones on doors/walls (where things hit) and to edges.
- **Edges and handles**: along door edges, locking bars, latches, step edges and hinge knuckles: polished-bare
  strip with `loss` pushed up by +0.3.
- **Edge lift**: add `Hedge = blur(topcoat_gone mask, 1px) - topcoat_gone` as a thin positive rim (the visible paint
  thickness), 0.1 to 0.2 mm. Convert to a one-or-two-px bright rim in albedo (paint cut edge is slightly lighter) and a
  matching normal ridge.
- **Slope-blur erosion** [S32]: before thresholding, erode `loss` with `O-SLOPEBLUR(mode=min, samples 16-32, intensity
  0.02..0.05)` using a crystal/Voronoi field as slope so the chip outline is fractal rather than blobby.
- **Colour assignment**: topcoat = paint colour * (macro fade) * (dirt); primer region = primer colour; bare steel =
  steel colour with dark oxidation mottling; rust region overrides; wet-stain streaks darken all.
- **PBR flags**: `metallic = bare_steel_mask (smoothed by 1px)`, 0 elsewhere (S1). `roughness`: topcoat 0.5-0.7 faded
  (chalking +0.1), primer 0.65, bare 0.35-0.5, rust 0.8-0.95. This metallic/dielectric split in a single map yields the
  correct highlight on chips (sparkle on bare steel) and kills the "everything looks like plastic" look.

**Corrugated container panel** specifics (profile numbers (our judgement) unless noted; container-spec numbers could not be
verified, see section 1): trapezoidal profile (flat crest ~25-35 percent, flanks ~15-20 percent each, flat valley
~25-35 percent), pitch 76 to 110 mm and depth 15 to 45 mm depending on wall [one manufacturer sheet seen in a search
summary: end wall 110 mm pitch / 45.6 mm depth, door 106 / 40 mm; not verified against ISO]. Build `H` as profile(u) + per-rib
manufacturing roll waviness + slight oil-canning (large soft low-frequency out-of-plane dents). Sequence:
- Panel width = container length direction: the ribs run VERTICAL. Rain streaks therefore flow down valleys (O-STREAK with
  rib crests as weak sinks, valleys as deposit). Valleys collect dust and grime: valley albedo x 0.7 and roughness +0.1.
  Crests wear to bare metal first (loss multiplier on crest mask x1.8).
- Panel-to-panel welded seams and bottom rail: horizontal weld beads with spatter; rust blooms start on the bottom 15 cm
  (splash zone + trapped water) and at the top rail's lower lip.
- Stencil markings (container ID, owner code, weights) as a decal layer with its own wear (paint on paint: chips take
  both) in a light cream (200,190,160 not white) at 60-80 percent opacity.
- Per-container variation lives in instance tint (hue +-6 degrees, value +-8 percent) and a per-instance random offset into a
  larger-than-tile texture (section 5); do not make containers look identical.
- One unrolled texture per face type is enough: side (long), door end (locking bars, hinges, rubber gasket, cam keepers),
  closed end (different corrugation).
**What makes it read real:** every chip has a step edge, chips sit on ribs and near seams, rust bleeds below chips,
valleys are dirty, colour is faded not saturated.

### 4.3 Rust

Rust is a family: (a) light orange surface bloom on thin films (S2 colour (118,68,35) is the measured mean);
(b) dark brown/purple-black thick scale; (c) fresh wet orange (brightest, ~ (170,90,40)); (d) white/grey-green zinc
oxide on galvanising (4.5); (e) yellow-brown ochre stains (iron-rich water runs) [S34b: references show everyday rust is
brown-orange with local green/blue/orange accents; our judgement for the specific RGBs]. Algorithm:
1. **Seeds**: chip cores (bare-steel mask), weld seams, fastener heads and holes, edges, bottom splash zone, horizontal
   ledges. Seed density map `S`.
2. **Growth**: `R = dilate_noisy(S, radius)`; i.e. `R = smoothstep(0, 1, 1 - dist_to_seed / (r0 * (0.5 + noise)))` with
   a long-tailed `r0` (1 to 40 mm), dist from O-EDT. Add anisotropy: stretch the distance along gravity (distance
   computed on a v-squashed field, factor 1.5 to 3) so blooms elongate downward.
3. **Undercutting**: the bloom extends BEYOND the bare steel under the paint: `R_under = dilate(R, 2..6 mm)` marks
   **blistered paint**: raise `H` +0.15 mm (domed blister), lighten the paint rim, tint paint toward brown (+8
   percent warm), and then cut a thin dark crack at the blister boundary; flake off a fraction (those become topcoat
   holes: feed back into the topcoat mask so rust and chips are causally linked). This is the single most believable
   rust-on-paint detail.
4. **Height**: pitting = `-(cellular noise thresholded) * R^2`, pits 0.2 to 1.5 mm deep, density rising with R;
   scale layers = flake cells (O-FLOODFILL ids) each with its own height offset +-0.3 mm and a bevelled edge (O-EDT in
   cell); roughness pitting.
5. **Colour**: `colour = ramp(R * (0.6 + 0.4*pit_depth) + noise*0.2)` with stops: bare steel (dark steel 90,85,80) ->
   orange-brown (150,85,40) -> brown (118,68,35) -> dark (70,40,28) -> purple-black (45,35,38) at deep pits. Pits
   are darker (cavity); flake tops lighter orange; wet streaks (O-STREAK) pull colour downward as a smear of
   (140,80,40) with decreasing opacity.
6. **PBR**: metallic 0 (S1 rule), roughness 0.65-0.95, with pits at 0.95, polished rust-on-steel edges (rubbed) at 0.5.
7. **Gravity run-off**: rust-stained water: streak sources at rust patches (O-STREAK), colour ochre
   (140,95,50) at 10-35 percent opacity, 2 to 8 px wide, over the lower surface.
**Reads real because:** rust has a cause (seed), spreads under the coating, drips down, and pits go deeper where it is
thickest.

### 4.4 Brushed metal / bare steel / aluminium

`H`: anisotropic noise: white noise blurred with a long directional kernel (L = 40..120 px along the grain, 1 px across)
at amplitude 0.01 mm; plus a few deeper scratches (existing `scratches` along the same angle +- 5 degrees, a minority
crossing at 30 to 80 degrees from hands/tools). Albedo = metal colour (S2) x (0.92..1.0) with scratch brightening;
roughness 0.25 to 0.45 modulated by scratch density (scratched = rougher in the scratch direction; our shader is isotropic
so put the average); wear = polished paths (lower roughness, brighter) where hands/feet touch. Add oil/finger smudges
(low-frequency blobs, roughness -0.1, albedo x0.95). Weld discolouration (rainbow heat tint, straw-to-blue) in thin
bands beside weld beads (our judgement; nice small real detail).

### 4.5 Galvanised steel (guard rails, conduits, ducts, vents)

New hot-dip galvanising shows **spangle**: crystalline zinc facets each ~ 3 to 20 mm, each a Voronoi cell with its own
brightness (+-10 percent) and an orientation-dependent roughness; model as Voronoi F1 cell id -> per-cell tone
`0.85 + 0.15*hash` and per-cell normal tilt of 1 to 3 degrees in a random direction (height tiles of 1-2 px bevel). Aged zinc:
dulls to matte grey (150,152,150), white oxide haze ("white rust", 220,222,220, rougher 0.8, metallic ->0.2 locally);
rust at cut edges, bolt holes and scratches (rust seeds as in 4.3). Metallic 1 for clean, falling to 0.0-0.3 under oxide and
dust (S1: intermediate metallic values are acceptable for thin dirt/oxide transitions).

### 4.6 Wood (planks, crates, pallets, posts, boards)

Wood anatomy [S29]: growth rings (earlywood vs latewood contrast), pores/vessels showing as grooves along the grain,
rays (visible on quartersawn), and a fibre direction field; knots distort ring surfaces [S30]. Our synthesis in 2D:
1. **Board layout**: boards 90 to 200 mm wide, 18 to 45 mm thick, random lengths (a plank run over 1.2 to 2.4 m), each
   with its own: seed offset into the ring pattern, tilt (cut angle), bow (sinusoidal edge offset up to 1 mm per 500), knot
   set, tone (+-8 percent), gap 1 to 4 mm with dark shadow.
2. **Rings**: treat the board as a slice of a cylinder (log) along its length: ring parameter
   `rho = distance of the sample from a pith line located (px0, py0) off the board`, where `py0` = depth of the pith below the
   surface (0.3-2 board widths), `px0` random; `ring_phase = rho / ring_spacing + 0.35*fbm_radial_distort`, `ring = latewood
   profile: pow(fract(ring_phase), 0.35..0.6)` (soft ramp then sharp drop). Ring spacing 1.5 to 6 mm for softwood
   pine/fir (our judgement). Flat-sawn boards show cathedral arches (cutting the cylinder off-centre: the above formula
   reproduces it); quarter-sawn shows straight stripes. Radial distortion noise gives blister/quilted figure, tangential
   gives curly figure [S29 summary].
3. **Fibres/grain**: anisotropic noise along the board axis (stretch 30:1) adds pore streaks; pores `dark thin dashes`
   scattered with density higher in earlywood; pore mask is also a height (grooves 0.05 to 0.2 mm) [S29: pore mask
   negated and scaled as height].
4. **Knots**: per board 0..3; knot centre c, radius 5 to 40 mm; rings bend around it (smooth-min of the trunk
   distance and a knot distance, [S30], using the polynomial smin from [S19c]: `smin = min(a,b) - k*h^2`, `h = max(1 - |a-b|/(4k),0)`);
   dark core, a ring of dark "kino" discolouration, sometimes a hole (dropped knot, depth 5 px).
5. **Weathering to grey** (UV + rain): lignin degradation converts surface to silvery grey: `grey_amount = sun*0.7 + rain*0.3 + noise`
   with up-facing and exposed faces greyest. Lerp albedo toward (105,100,95) preserving the ring contrast at 40 percent;
   raise roughness to 0.9; raise grain (swelling: raised latewood ridges 0.1-0.3 mm after erosion of earlywood, which
   makes the grain bold and tactile; this is the signature of weathered boards: invert ring profile in `H`).
   Cracks/checks along the grain at ends (shrinkage) 1-3 mm wide, 20-200 mm long, tapering.
6. **Man-made detail**: nail heads (round, 4-6 mm, dark rust streak below each, 5 to 20 mm), saw marks (fine
   perpendicular arcs), stencil or paint remnants, end grain (separate small texture region: dark, rough, with radial checks).
7. Corner wear: handled by geometry bevel + vertex curvature, with a light worn edge strip.
PBR: albedo as above, roughness 0.8-0.95 (weathered) / 0.5-0.7 (painted), metallic 0.
**Reads real because:** per-board offsets and arches, raised grain after weathering, nail stains, split ends.

### 4.7 Sandstone / strata (cliffs, mesa walls, boulders)

1. **Strata geometry**: bands with thickness drawn from a heavy-tailed distribution (0.1 to 3 m). Each band has a
   **hardness** `k` in [0,1] (our terrain already has a hardness mask): hard bands protrude (cliff-forming), soft bands
   recede (slopes with scree). Height profile `Hs(z) = sum over bands (ledge step * hardness)` plus erosion lobes
   with horizontal stretching (domain warp along x) so lobes are not identical along the wall.
2. **Colour per band** (not one ramp for the whole cliff): each band picks one entry of a small palette (ochre 150,95,60;
   cream 190,160,120; red 125,70,50; grey-brown 110,95,85; S2 brick (142,88,70) as the red anchor) with +-10 variation.
   Within a band: fine laminations (thin horizontal stripes, 0.5-3 px, tone +-6) and cross-bedding (diagonal sets inside
   some bands: stripes at 15-35 degrees, truncated at band boundaries).
3. **Weathering**: vertical drip/streak patterns (O-STREAK) with dark **desert varnish** (manganese-iron, blue-black
   (60,45,40), 15-40 percent opacity) on vertical faces, light bleached tops, salt/white bloom under overhangs; pits and
   honeycomb weathering (tafoni) in soft bands: cellular noise thresholded, depth 5-20 mm.
4. **Cracks**: two orthogonal vertical joint sets (spacing 0.5 to 3 m) via straight-ish Voronoi-less lines with jitter;
   joints widen with weathering; fill with darker dust.
5. **Dust/sand** deposits on ledges (V-UP + O-GATE) and talus below (terrain level, section 6).
PBR: roughness 0.85-0.95; metallic 0; micro-height strong (these are coarse rocks) for POM on near surfaces.
The current "bacon strip" look (D8) comes from uniform bands and a single ramp: fix = per-band palette + per-band
hardness + lateral breakup + vertical varnish.

### 4.8 Sand with ripples (terrain sand, dunes, drifts)

Physical model [S18]: wind-blown grains hop (saltation); impacts eject low-energy grains that creep (reptation), and
the "screening" instability produces ripples whose profile is asymmetric (gentle windward/stoss side, steeper lee side),
oriented **transverse to the wind**, chain-like with bifurcation defects; the preferred wavelength in the linear model is
about six times the mean reptation length; final wavelengths scale with grain size and wind strength; ripples
appear on dune surfaces and orient to local wind. Numbers for the game (our judgement): wavelength 4 to 15 cm, height
3 to 10 mm (index 1:15..1:20), so only POM/normal map detail (not geometry).
Texture synthesis (cheap, no CA needed):
```
phase  = dot(p, wind_perp) * k  +  A_w * fbm_low(p)         // k = 2pi/wavelength; A_w 1..3 rad of warp makes crests wander
phase += B * ridge_noise(p*0.3)                              // adds bifurcation lines (dislocations)
prof   = asymmetric_wave(phase)  // e.g. s = fract(phase/2pi); prof = s < 0.7 ? s/0.7 : (1-s)/0.3 -> (gentle up, steeper down), then smooth
amp    = A0 * (0.4 + 0.6*gate)                              // some patches flat, some rippled
H      = amp * prof + fine_grain_noise(1-2px, 0.02*amp)
```
Wavelength variation: `k` modulated ±20 percent by low-frequency noise; crest direction rotates with local wind (use
terrain gradient: on slopes, ripples rotate toward the fall line, (our judgement)). Grains: albedo noise at 1 px of +-5 percent,
sparkle layer (glitter) with per-texel random threshold, shader side, see 5.6. Colour: crests slightly lighter, troughs
slightly darker and less saturated; small dark mineral specks (garnet/magnetite) sparse; footprints/tracks as decals.
Sand does not look like sand without: (1) shader-side glitter + wide soft specular [S17], (2) strong low-angle shading
(ripples visible only at golden hour: this is a win for our lighting), (3) drift lines against obstacles, (4) transitions
to gravel/rock with height blend [S12].

### 4.9 Packed dirt / gravel

Dirt (`H`): low-frequency undulation (ruts, hoof/boot dips, 5 to 30 cm) + mid crack network (dried-mud 3.5(1) with 10 to
30 cm cells, only in low-lying wet-then-dry areas) + fine soil grain + embedded pebbles (Voronoi cells 3-20 px, only 8-20 percent
visible, pushed into surface with a dark contact ring (AO) each) + compaction polish lanes (roads: lower roughness 0.7
in wheel lanes) + tyre tracks (two parallel shallow grooves with herringbone tread cross-hatch, decals). Colour
(120,100,78) +-18; wet patches (-20 value, roughness 0.6), salt-white crust patches. Gravel: Voronoi stones, per-stone tone from
cell id, each stone `H = dome(cell distance)` with random aspect/rotation, gaps filled with dirt via O-HEIGHTBLEND [S12]
(sand fills cracks between stones). Sizes: 5 to 30 mm for road base gravel, 30-120 mm for ballast/scree.

### 4.10 Asphalt

Binder + aggregate: base near-black (70,68,66 aged; 58 fresh [S2]) with aggregate chips 2-8 mm lighter (100-130),
~15-30 percent visible after wear (fresh asphalt is mostly binder: more aggregate shows with age; our judgement),
albedo bleached grey by sun with age. `H`: aggregate domes (Voronoi 2-6 px) with a fine grain (white noise blurred
1 px). Features: alligator cracking (3.5(1) at 10-40 cm cells, only in wheel paths), longitudinal cracks with sealant
(black, slightly shiny 0.4, lighter edge), patches (rectangular, different tone and finer grain, crisp edges),
potholes (rare, crisp), oil drips (dark glossy: albedo -25 percent, roughness 0.45) along lane centres and under parked
machines, tyre rubber marks (dark lines + shine), faded line markings: paint (cream/yellow (190,170,95); never saturated
(255,220,0)) with abraded edges (3.0 operators: loss mask from aggregate height: paint only stays in the low parts, so
markings look worn by the stone texture).

### 4.11 Rubber (tyres, seals, mats)

Albedo 45-55 sRGB flat, roughness 0.7-0.85 with +-0.05 noise; micro-texture: fine moulding orange-peel (1 px), flash/mould
line (thin raised seam), dust bloom (lighter grey (85,82,78) at 20-40 percent on up-facing/stretched areas, roughness
0.9), cracks (sun checking: many tiny parallel cracks perpendicular to flex direction 1-3 mm) on old tyres. Tread:
height-based (lug blocks, sipes, 8-12 mm deep for passenger tyres; drive blocks for trucks), tread edges worn lighter.
Sidewall lettering raised 0.5 mm. Mud/dust in grooves (cavity).

### 4.12 Plastic (moulded housings, drone/turret shells, cables)

Matte ABS: albedo 55-75 sRGB (dark grey) or 150-170 (light grey), roughness 0.35-0.6 with a faint orange-peel/SPI texture
(`H` amplitude 0.02 mm, fbm 2-4 px), moulding artefacts (ejector pin marks as round shallow dimples 3-6 mm on hidden
faces, parting line seams, sink marks over ribs: soft shallow depression), UV-yellowing of light plastics
(+8 percent yellow), scuffs (light lines, roughness down: polishing), dirt in recesses; text/icons as raised or printed
decals. Cleaner sci-fi machines: use satin (0.3 to 0.45) with panel-edge colour variation. Cables: roughness 0.4-0.55,
braided/ribbed height along the length. F0 0.04 fixed. Emissive only on small lens/LED elements (and never the whole panel
as in the current weapon, D10).

### 4.13 Canvas / fabric (tarps, sandbags, webbing)

Weave as height: two perpendicular thread sets: `Hu = sin-based threads along u`, `Hv` along v, over/under checker
pattern (plain weave): `H = max(a(u)*b(v)* checker, ...)`; thread pitch 0.3 to 0.8 mm (canvas) which is below texel scale at
1 mm/px, so use a detail normal tile at 0.1 m / 512 px for close views plus albedo thread noise; slub (thick-thin
irregular threads: per-thread width noise), fraying edges, wrinkles via low-frequency anisotropic noise (folds
elongated along tension lines) driving both normal and AO. Albedo: olive (85,85,60) / tan (150,135,100) with
dye fading and mud/dust stains; roughness 0.9-1.0, sheen at grazing angles (shader permitting; otherwise fake with
a Fresnel-boosted roughness-down term). Sandbags: lumpy lofted forms with seams, fabric tension wrinkles at the tied
neck, dirt/sand dust bleeding; a few torn with sand spill decals.

### 4.14 Yard slab / large ground plane (the "empty slab", D7)

Construction rule: a slab material is a **tile of unique detail (macro 1.5 to 4 m) + seams + per-slab variation in
the world**. In texture: slab with 2 to 3 expansion joints per tile; joint = 6 to 15 mm groove with fine sealant
dark strip (cracked and missing in places), arris spalling at joint edges (chips every 0.3 to 1 m), a **curing/trowel
pattern** (broom finish: fine parallel striations perpendicular to traffic, 1 mm), **aggregate exposure** in worn lanes,
oil stains (dark, roughness -0.2, irregular with feathered edges), tyre scuffs, paint stencils (lane/range lines, numbers,
hazard chevrons) with wear, surface cracks with sand/dust packed in. In the world (shader/vertex): per-slab tone offset from
slab-id hash (+-8 sRGB), slab height offset/tilt (geometry heave 5-20 mm at joints), repair patches (different tone),
dust drift along lee edges, weeds in joints (tiny sprites, section 9).

## 5. Shader-side anti-repetition and variation

### 5.1 Options, cost, verdict

"Fetch" = texture fetches per map per pixel (a material has albedo, normal, ORM(+height) so multiply by up to 3).

| Technique | Fetches | What it does | Weakness | Source |
|---|---|---|---|---|
| Plain tiling | 1 | baseline | obvious repeats at 2 to 20 tile widths | n/a |
| Macro modulation (multiply by low-frequency world-space noise or a 1-fetch macro tile at ~0.02 cycles/m) | +1 cheap (or 0 if analytic) | breaks tone repetition for the cost of ~nothing | does not move the features | (our judgement) |
| Index-driven offsets: low-frequency field picks 1 of 8 virtual offsets; blend two with `smoothstep(0.2,0.8, f - 0.1*(difference of the two samples))` | 2 (+1 cache-friendly LUT fetch) | cheapest real de-tiling; variation scale 0.005 | ghosting in blends if the offsets are unlucky; seams if the variation field is not smooth | [S5 technique 3] |
| Tile offset + mirror with blend: hash `floor(uv)` for offset + flip, 4 neighbours, `smoothstep(0.25,0.75, fract(uv))` | 4 | non-repeating pattern; works on triangles/hexes; needs `textureGrad` | blur in blend zones, hash aliasing at distance | [S5 technique 1] |
| Smooth Voronoi blend: 3x3 cells, `w = exp(-5 d^2)`, divide by sum of weights | 9 | most organic | bandwidth heavy | [S5 technique 2] |
| **Hex-tiling** (Mikkelsen): triangle grid, 3 randomly offset/rotated tile samples blended by `w^gamma` | 3 | rotation breaks directional features (pebbles, grain); adaptive blend keeps normals crisp; no precompute | contrast loss on colour (fixed by S-curve) | [S6] |
| Histogram-preserving blending (Heitz-Neyret) | 3 + 1 LUT | preserves contrast exactly | needs Gaussianised texture + inverse LUT; **S7 not read** | [S6 description] |
| Vista/macro UV set: second UV set at 1/8 to 1/16 scale, lerp by camera distance | +1 | stops mip collapse to a single flat colour at distance; gives rocks interesting far detail | needs a camera-distance fade; pixelated close up so alpha it out | [S13] |
| Per-vertex random rotation ("tile hiding"): rotation 0..15 rad per vertex from world position | 4 on a terrain vertex blend | very effective for terrain layers | defeats layer merging so cost rises | [S13] |
| World-space grunge overlay (shared 512^2 grunge, triplanar or planar, 2 scales) | 1-2 | unique macro/meso breakup on ANY mesh with no UV work | needs the right masks (below) | (our judgement), pattern of S33 |
| Vertex colour (AO, curvature, ground, random tint) | 0 | per-object uniqueness | vertex-resolution only | S33 pattern; (our judgement) |
| Decals (mesh or projected) | 1 per decal | unique marks | need placement logic | S13, S15, S14 |

### 5.2 Recommendation for Kestrel Range

1. **Terrain ground layers (large surfaces, tile world size 1.5 to 4 m, seen from 1 to 150 m): hex-tiling [S6].** Compute the 3
   vertex ids / weights ONCE per pixel and reuse them for albedo, normal and ORM; fetch 3 x 3 = 9 per layer in the
   worst case, so: (a) run it for the DOMINANT layer only per pixel (skip layers with blend weight < 0.15), (b) fade to
   plain sampling + macro modulation beyond ~60 m where tile boundaries are invisible and bandwidth matters most,
   (c) in the near field (< 3 m) plain sampling is fine and cheaper if the tile is >= 2 m. On an integrated GPU the risk is
   bandwidth/ALU on 2.3 Mpx at 45-60 FPS; we have no measurement of Arc 140V cost here (our judgement: 9 fetches of a
   block-compressed or 8-bit texture for the dominant layer is affordable; measure with the dynamic-resolution path
   first, and keep an "off" quality tier).
2. **Props, bunkers, containers (UV-box mapped, tile 1 to 2 m):** macro modulation + world-space grunge + per-instance tint
   + a per-instance UV offset/rotation of 90-degree steps + vertex AO/wear. No hex tiling on small props.
3. **The 512 to 2048 px source texture itself is the other lever**: make the CPU-generated tile large and non-periodic where
   it matters (hero slab, sand, dirt: 2048, one unique 4 m patch per tile) and use periodic noise whose lowest octave has
   period 1 (see 3.7). Memory: a 2048 RGBA8 map with mips ≈ 22 MB; albedo+normal+ORM ≈ 66 MB per hero material, so limit
   2048 to about 4 materials.
4. **Index-driven offset [S5 T3]** is the cheap fallback quality tier (2 fetches).
5. **Detail normal layer** (existing shared HF detail normal): sample with a rotated/scaled UV (two scales, 0.8 and 3.1
   cycles per tile-size, incommensurate) so detail never aligns; fade out by distance to prevent shimmer.

### 5.3 Hex-tiling: the algorithm, exactly as published [S6] (WGSL port outline)

```
st *= 2*sqrt(3)                                   // scale input into the triangle lattice
skewed = (st.x - 0.57735027*st.y, 1.15470054*st.y) // gridToSkewedGrid = [[1, -0.57735027],[0, 1.15470054]]
base = floor(skewed); t = (fract(skewed), 0); t.z = 1 - t.x - t.y
s = (t.z < 0) ? 1 : 0;  s2 = 2*s - 1
w1 = -t.z*s2 ;  w2 = s - t.y*s2 ;  w3 = s - t.x*s2
vertex1 = base + (s, s) ; vertex2 = base + (s, 1-s) ; vertex3 = base + (1-s, s)   // integer lattice ids
hash(p)  = fract(sin( (127.1*p.x + 311.7*p.y , 269.5*p.x + 183.3*p.y) ) * 43758.5453)   // offset per vertex (vec2)
cen(v)   = ( (v.x + 0.5*v.y), v.y/1.15470054 ) / (2*sqrt(3))                           // tile centre back in st space
angle(v) = wrap_pi( abs(v.x*v.y) + abs(v.x+v.y) + PI ) * rotStrength                    // per-vertex rotation
st_i     = rot(angle_i) * (st - cen_i) + cen_i + hash(vertex_i)
sample_i = textureSampleGrad(tex, st_i, rot_i*dpdx(st), rot_i*dpdy(st))                // grads MUST follow the rotation
```
Blend weights: `W_i = delta(sample_i) * w_i^gamma ; W /= sum(W)` with **gamma = 7, beta = 0.6** [S6].
- Colour: `delta = (1-beta) + beta * luminance(rgb)` using (0.299, 0.587, 0.114); then apply the Perlin-Hoffert gain S-curve
  to `W` with **r = 0.65 to 0.75** (S6 conservative range; 0.75 for albedo and roughness in their figures), renormalise.
- Normal map: convert each sample to a derivative `d = -(n.x, n.y)/max(|n.z|, |n|max/128)` (clamp so the derivative range is
  [-128,128]); `delta = (1-beta) + beta * sqrt(|d|^2/(1+|d|^2))` (steeper slope gets more weight: crisper crests,
  no mush); r = 0.5 (no S-curve) for normals; rotate each derivative back by its tile rotation (`d_i = rot_i * d_i`)
  BEFORE blending (this is why rotation is possible for normal maps); blend derivatives; final normal
  `normalize(-d.x, -d.y, 1)` (negate `d.y` if the project's texture v is flipped).
- Parameters to expose: rotStrength (0 off .. 1 full +-pi), r (contrast), tile scale. Roughness/ORM are sampled like colour
  (use luminance of the channel or of albedo as `delta`).
- Gotcha: the `hash` uses `sin` with a large multiplier; on some GPUs this loses precision at large `|p|`; since lattice
  ids are small integers per tile this is fine, but wrap ids with `mod 4096` for planet-sized coordinates.
- This is the best fidelity-per-cost option from the sources; it is also trivial to evaluate on the CPU for baking a
  "de-tiled 4x4" material if the shader budget is tight.

### 5.4 World-space overlays: the variation stack for any mesh

Inputs: world position, world normal `n`, per-vertex `(ao, curv, ground, rnd)`, a 512^2 RGBA "grunge atlas" (R: coarse
clouds, G: streaky/vertical, B: speckle/aggregate, A: scratches), sampled triplanar at two scales (0.4 and 0.07 cycles
per m), and the material's own height/cavity channel (ORM alpha, ORM R for AO).
```
g1 = grunge(world*0.4) ; g2 = grunge(world*0.07)               // 2 fetches (use the top 2 triplanar axes only)
macro   = lerp(0.82, 1.18, g2.r)                                // large-scale tone drift
albedo *= macro ;  roughness += (g2.r-0.5)*0.12
// dust: up-facing, not occluded, gated
dust    = smoothstep(0.55, 0.9, n.y) * (1 - ao) * smoothstep(0.3, 0.75, g1.r + 0.2*g2.r) * dust_amount
albedo  = mix(albedo, dust_colour, dust*0.7);  roughness = mix(roughness, 0.95, dust);  n = normalize(mix(n, up, dust*0.5))
// base-of-object dirt skirt
skirt   = (1 - smoothstep(0.0, 0.5, ground)) * (0.4 + 0.6*g1.b)
albedo  = mix(albedo, albedo*0.55 + ground_tint*0.45, skirt)    // ground_tint = terrain macro colour at world xz (section 6.5)
// vertex-driven wear with texture breakup (the smart-mask pattern [S33])
wear    = smoothstep(0.5-w, 0.5+w, curv*curv_gain + (g1.a - 0.5)*amp) * (1 - ao*0.8)   // AO masks recesses (S33 "AO masking")
albedo  = mix(albedo, wear_colour, wear); roughness = mix(roughness, wear_rough, wear); metallic = max(metallic, wear*is_metal)
// water streaks on vertical faces, gravity along -y in world space
streak  = (1 - abs(n.y)) * smoothstep(0.55, 0.8, g1.g) * stain_amount ; albedo *= 1 - 0.35*streak
```
All thresholds are (our judgement) and per-material params. The key design points: masks gated by AO and normal;
two unrelated scales; breakup by grunge so no mask is a clean gradient.

### 5.5 Decals

- **Baked into the textures** where location is intrinsic to the surface (container stencils, tie holes, seams).
- **Mesh decals** (a few hundred small quads/strips lifted 0.5-2 mm, alpha-blended, depth bias or polygon offset), drawn from
  a procedurally generated decal atlas (1024 or 2048 RGBA with albedo-alpha + normal-height + roughness in sub-rects):
  drip/streak (long thin), leak under a seam, oil stain, rust bloom, scorch/soot, bullet impact, spall chip, crack, tyre
  tread mark, footprint, sand patch, number stencil, hazard stripes, hand-print, weld streak. Placement by rules (section 9):
  leak decals below horizontal seams and ledges, scorch around launcher muzzles, tyre marks along road splines.
- **Projected box decals** (needs depth-buffer reconstruction) as the later upgrade; Wildlands and BF3 both layered decals
  onto the terrain [S15, S14]; CoD uses procedural decals with zero memory cost on terrain layers [S13].
- Runtime decals (bullet holes, scorch from explosions, craters): small ring buffer of 256 to 1024 mesh decals.

### 5.6 Sand and glitter (shader), per the Journey reconstruction [S17]

All constants from a reconstruction that its author describes as partly guesswork; use as a start, tune by eye:
- **Normal detail:** four tiles: steep and shallow, each with an X variant and a Z variant, blended by terrain slope and by the
  local direction: `xz_rate = saturate(atan(|nz/nx|) ... ^9)`, `steepness = saturate((atan(1/ny))^2)`; blend shallow vs steep
  by `steepness`, steep X vs Z by `xz_rate`. Result transformed to world with the TBN and scaled (scale 0.1 to 2 tested).
- **Glitter:** `mask = saturate(1 - 2*dot(N,V))`, `mask = pow(mask, 10/range)`; two noise samples `p1, p2` offset by time*0.0005..0.001
  and view vector (0.004..0.006); `g = pow(4*p1*p2, glitterness)`; `g = max(0, (g*mult - 0.5)*2)`; sparkle = g * mask.
  Our static scene: use a fixed per-texel hash instead of time scrolling; sparkle appears when `dot(reflect, light)`
  within a narrow cone, so it twinkles as the camera moves.
- **"Ocean specular":** Blinn `H = normalize(V+L)`; `spec = pow(dot(N_geom,H), 10/baseRough) * pow(dot(N_detail,H), 10/detailRough)`;
  the large lobe selects WHERE the sparkle band is (a wide sunset path across dunes), the detail normal supplies the
  shimmer. Sand diffuse: Oren-Nayar with roughness ~0.5 (A = 1 - 0.5*s2/(s2+0.33), B = 0.45*s2/(s2+0.09), s2 = sigma^2).
- Our golden-hour sun makes this the highest-payoff single shader for the "desert" feel; implement it for the sand layer only.

## 6. Terrain texturing brief

Goal: a 512 m mesa basin with sand, packed dirt, gravel, sandstone cliffs and scree that does not read as three
tiling layers painted by slope. Vertex spacing is 1 m, so vertex-colour weights alone are far too coarse; detail must come
from the height channel of each layer, from distortion of the weights, and from a macro colour map.

### 6.1 Bake the driver maps once (CPU, at generation)

Resolution: 1 to 2 m per texel for the 513^2 height, plus 0.5 m for local maps in the central 250 m. Maps (precedent:
Horizon's world-data set has height, erosion wear/flow/deposition, cavity, colour variance maps, roads, objects [S16];
Wildlands drives materials by slope, height, flow, density, deposition and curvature maps [S15]):
- `slope` (degrees), `aspect` (for ripple direction and sun-facing fade), `altitude above local base` (for strata),
- `curv_convex`, `curv_concave` at 2 radii (O-CURV, radii 3 m and 12 m),
- `ao` (O-AO with radius 30 to 60 m, for macro darkening in gullies),
- `flow` (O-FLOWACC) and `deposit` (from the erosion sediment map), `wear` (net erosion),
- `wetness proxy` = normalised `flow * (1 - slope/45)` (drives dark soil, salt crust patches, vegetation),
- `traffic` (roads, pads, range lanes: from the level layout) for packed dirt,
- `wind lee` (for sand drifts, from the terrain and the global wind direction).

### 6.2 Layer assignment rules (to produce the three vertex-colour weights + extras)

| Layer | Where (our judgement; thresholds to tune) | Notes |
|---|---|---|
| Rock (sandstone) | slope > 32 to 40 degrees (smoothstep band 6 deg), OR high `wear`/hard stratum, OR strong convex curvature on ridges | triplanar when slope > ~45 deg (6.4); strata colour from world y (6.6) |
| Scree / gravel | slope 22 to 36 deg band below a cliff (the engineer's repose-angle dilation already defines scree zones), also wash beds (high flow, low slope) | height-blend with sand and rock |
| Packed dirt / compact soil | traffic maps, pads, mid slopes 8 to 22 deg, concave areas with moderate flow | compaction polish where traffic |
| Sand | slope < 15 deg, low flow, wind lee, basin floors, base of cliffs on the lee side | ripples (4.8), drifts, glitter (5.6) |
| Dust veil | any up-facing; amount from `1 - slope/50`, low occlusion; gate by noise | overlay, not a layer |
| Dark/wet soil, salt crust | high `wetness proxy`, concave basins | rare accents |

Convert the rules to weights with soft ramps and then to an RGB/A weight set; add noise to weights before the height blend
(`w' = w + (n_lowfreq - 0.5)*0.3`) so boundaries are not parallel to contours.

### 6.3 Height-based layer blending (what the existing three-layer shader should become)

Per layer store height `h_i` in the albedo alpha (or ORM alpha; sampled with the same fetch) [S12]. Blend for any number of
layers (generalisation of S12's two-layer formula; (our judgement) for the N-layer extension):
```
a_i  = weight_i (vertex/map weight after noise distortion)
hp_i = h_i + a_i                      // opacity raises a layer; S12
m    = max_i(hp_i) - d                // d = transition band in height units; S12 used 0.2
b_i  = max(hp_i - m, 0)
out  = sum_i(c_i * b_i) / sum_i(b_i)  // same b_i for albedo, normal derivative, roughness, AO
```
With `d` small (0.05..0.1) boundaries become crisp and follow the layers' micro-relief (sand collects in cracks between
stones; stone tops poke through sand); larger `d` gives soft transitions (dust, grass-to-dirt). Set `d` per layer pair
(rock-over-sand crisp; sand-over-dirt softer). The layers' stored heights must therefore be good height fields: sand 0.2..0.5
with ripples, gravel stones 0.6..1.0 domes, dirt 0.3, rock strata 0.4..1.0 (this is why section 3.0 insists on
height-first). Add `sum b_i > 0` guard. Cost: one weighted sum per extra layer on top of the sampling.

### 6.4 Triplanar for cliffs, done correctly

Use triplanar projection for the rock layer where the heightfield normal is steep; planar XZ mapping stretches vertically on cliff faces.
- Weights: `w = max(|n| - bias, 0)^k` normalised, bias 0.2, k 4..8; or `smoothstep(sharp, 1, |n.axis|)` [S11]. Skip a
  projection whose weight < 0.1 (cliffs mostly use 2 axes; saves fetches). 
- UVs: `uvX = p.zy, uvY = p.xz, uvZ = p.xy`; flip the horizontal UV by the sign of the axis normal so textures are not mirrored on
  the back faces.
- Normals (the part most often wrong): the tangent-space map is in each projection's own frame; blend it with the geometric normal in
  a space where the maths is valid. **Whiteout** [S9]: `r = normalize(b.xy + d.xy, b.z * d.z)` per projection with `b` the swizzled
  geometric normal for that projection (X: `(n.z, n.y, n.x)`, Y: `(n.x, n.z, n.y)`, Z: `(n.x, n.y, n.z)`), then
  swizzle back to world (`xyz` from `zyx`, `xzy`, `xyz`) and weight-sum [S11 shows the swizzles `zyx`, `xzy`, `xyz` and the
  sign correction `d.z *= sign(n.axis)` on negative-facing axes]. Our recollection of Golus's published form (S10 not read) is:
  `tnX = (tnX.xy + n.zy, abs(tnX.z)*n.x)` and likewise for Y with `n.xz` and Z with `n.xy`, then
  `normalize(tnX.zyx*w.x + tnY.xzy*w.y + tnZ.xyz*w.z)`; this agrees with the whiteout formula of S9.
- Choice [S9]: UDN (`b.xy+d.xy, b.z`) is cheapest and fine when the detail map is 2-component; RNM keeps the most detail at similar cost
  (`t=(bx,by,bz+1)`, `u=(-dx,-dy,dz)`, `r=normalize(t*dot(t,u)-u*tz)`); PD (add slopes) suits lerping between materials; AVOID plain
  linear/overlay. Recommendation: whiteout for triplanar, RNM for detail-normal-over-normal-map on UV-mapped props.
- Also weight, not unit, accumulation: UE's high-quality triplanar multiplies each tangent normal by its mask before
  mixing in a basis built from the geometric normal; unit-length mixing washes out contrast [S12b].

### 6.5 Macro colour map over the whole terrain

Generate a 2048^2 (25 cm per texel at 512 m; 1024^2 is the fallback) RGB map at generation: base colour by layer weights, then multiply by a
tone field built from: strata/altitude bands on cliffs (hue shift per band), AO (darker in gullies), slope aspect (south
faces bleached, north faces darker/cooler), flow/deposit (darker soil in washes, pale deposits), noise at 3 scales, large
wind-streak patterns on sand (elongated along the wind), traffic/wear, and "story" painting (burn marks, oil, drifts).
Apply multiplicatively with a soft lerp: `albedo = lerp(albedo, albedo * (macro/mean_macro), strength 0.6..0.9)`. This is the
shipped solution: BF3's terrain has a colour map "used as an overlay on top of shader splatting" [S14]; CoD tints
clutter and meshes from a very low-resolution version of the same data so that rocks and grass match the ground [S13].
One fetch, huge payoff for D7/D8. Also write macro roughness (wet darker) and macro AO (cheap) into the other channels.

### 6.6 Cliff strata (material side)

Colour bands from WORLD HEIGHT so they align with terraces in the geometry: `band = floor((y + warp(x,z)) / band_thickness_i)`
via a 1D palette texture (64 texels) indexed by `fract(y*scale + noise)` with per-band hardness in the alpha used to scale
normal intensity and roughness; plus the lamination/cross-bedding detail (4.7). Add vertical varnish streaks (grunge G channel
stretched along y), ledge dust (`n.y` gate), and lichen/dark stain in concave AO regions. Strata hardness from the terrain's own
hardness mask should be baked into the macro map (A channel) so that hard bands look dense and darker, soft bands
paler and rougher.

### 6.7 Sand detail

Implement 4.8 (ripple height tile, wind-perpendicular, rotated per region using the local wind map; amplitude gated by
a macro mask so there are flat patches and rippled patches) plus 5.6 (glitter + ocean specular + four-way steep/shallow normal blend)
plus drift shapes: small barchan/lee drifts behind obstacles (wind-lee map), crest lines along dune ridges (ridged noise along
the heightfield, lighter crest, sharp slip-face shadow). The sand/rock and sand/gravel boundaries use the height blend
(6.3) so sand "fills" the relief.

### 6.8 Rock and prop integration

[S13] describes two techniques that apply directly: **skirts** (morph the mesh's lowest vertices to the terrain height AND
blend the pixel colour to the terrain colour as a function of height above the terrain) and **mesh tinting** from the terrain's
low-resolution colour so one rock mesh looks unique in each place. Ours:
1. Bury rocks and base props 3 to 15 cm below the terrain at placement (using the heightfield), with a random tilt to rest.
2. Shader: `skirt = 1 - smoothstep(0, 0.35, height_above_terrain)`, `albedo = mix(albedo, albedo*0.5 + macro_colour*0.5, skirt)`,
   plus dust on up-facing and AO darkening (5.4). Mesh vertex attribute `ground` (V-GROUND) feeds it; for large rocks
   compute per fragment from world y minus a terrain-height fetch.
3. Geometry: add a sand/dirt "apron" wedge ring (a flat flared skirt mesh, 10 to 40 cm) at big rocks, containers, bunker
   bases; its colour = the macro colour, its material = the dirt/sand layer; drifts on the lee side.
4. Wildlands' placement rules for rocks (material, curvature, slope alignment, cliff, road detection; kept out of camps, roads and
   footpaths; per-ecosystem variation) [S15] map to our `scatter` density maps.

### 6.9 Terrain parallax

CoD does not support parallax on terrain and uses only a cheap parallax for ice [S13]; no source documents parallax on a
height-blended terrain. Our judgement: POM only on the planar (non-triplanar) layers (gravel, dirt, sand) within ~6 to 10 m of the camera,
8 to 12 steps, depth scale 2 to 5 cm, fade to normal-mapped by distance, using the blended height (6.3) so parallax and
blend agree. Skip POM on triplanar rock (cost and swimming); give rocks real geometry (section 8).

### 6.10 Distance-based breakup and macro (summary)

Near (< 5 m): plain sampling + detail normals + parallax. Mid (5 to 60 m): hex-tiling (5.3), macro colour map,
vista UV macro contribution [S13]. Far (> 60 m): vista UV + macro map dominate; micro detail faded out ("alpha in macro, alpha out
micro with camera distance" [S13]; note that CoD's virtual-texture version had mip discontinuities, which does not affect a
direct shader implementation).

### 6.11 Dynamic and decal layers

A 1024^2 RG "dynamic splat" over the central compound (craters, scorch, tyre/foot tracks written at runtime, 0.25 m per texel)
multiplies/overrides the base weights and adds a height depression to the sampled height (parallax + normal). Wildlands uses a
virtual-texture decal layer with albedo/normal/height and Houdini scattering [S15]; BF3 used spline/quad decals and a
destruction depth map controlling crater depth [S14]. Ours: mesh decals for authored marks (5.5), dynamic splat for
runtime events.

## 7. Hard-surface modelling brief

### 7.1 Bevels and their shading (so edges catch light and do not look pillowy)

Rules (our judgement, informed by S35 for the workflow and S9 for the normal maths; the Blender Weighted Normal manual S26
was seen only as snippet):
1. **Every visible hard edge gets a bevel**, sized in real units: concrete cast chamfer 15 to 25 mm; steel plate edge break 1 to 2 mm;
   machined/cast housing fillets 3 to 8 mm; plastic housings 1 to 3 mm; rubber/gaskets 2 to 5 mm; viewmodel small parts 0.5 to 1.5
   mm (seen from 0.4 m they must exist). Bevel width `r = clamp(0.04 * min_part_dimension, r_min, r_max)` per part class. Segment count 1 (chamfer;
   small/medium parts and all LOD1+), 2 (default), 3+ only for hero curvature seen large.
2. **Smoothing = crease angle + area x angle weighting.** Vertex normal `N_v = normalize(sum_f (A_f^p * theta_{f,v}) * n_f)` over the faces `f`
   adjacent to `v` that lie within the crease threshold (25 to 35 degrees; the toolkit already has `crease_deg`), where `A_f` is face
   area, `theta_{f,v}` the corner angle at `v`, and `p = 1` (p in [0,2]; p=0 is plain angle weighting). Rationale: the big flat faces dominate
   the average at the shared bevel vertices, so large faces stay flat-shaded and the narrow bevel strip carries the gradient from one face
   normal to the next. Plain averaging bleeds shading into large faces ("pillow shading"). This is the "weighted normal" idea; Blender
   offers face-area, corner-angle and combined modes plus a threshold under which weights are treated as equal [S26, SNIPPET].
3. **Support loops are a subdivision-surface device and are useless for runtime meshes** that are lit directly; use bevel
   segments + weighted normals instead [S35 recommends edge-weighted bevels over manual support loops; note it also says some manual
   supporting edges remain needed on large spans].
4. **Triangulate convex**: avoid thin slivers and concave quads on curved bevels; hand-triangulate rounded low-poly areas so faces stay
   convex; avoid n-gons that get triangulated arbitrarily [S35].
5. **UVs on bevel strips**: with box/world mapping use the dominant-face projection of the adjoining big face for the strip's two
   boundary rows (continue the projection around the corner) so there is no visible texture break on the bevel; metric UVs (1 unit = tile size).
6. **Tangents**: compute per-vertex tangents from UV derivatives and normal (MikkTSpace-like), orthogonalised, after normal weighting.
7. Edge wear and bevel highlight come from V-CURV (3.8): the bevel strip is exactly where convex curvature lives, so it
   receives the wear colour and lower roughness automatically.

### 7.2 Texel density and UV rules for box/cylinder mapping

(S40 Polycount texel-density page could not be opened; S1's section heading exists but gave no figures.) Our judgement:
- Define **metres per tile** per material (concrete 2 m = 1024 px ≈ 512 px/m; steel panels 1 m; containers 1 tile per
  panel; wood 0.5 m; fine metals 0.25 to 0.5 m). Mesh UV = world metres / tile size, so density is automatically consistent across props. Target
  densities: environment 256 to 512 px/m (far/mid), props 512 to 1024 px/m, hero props and enemies 1024 to 2048 px/m, weapon
  viewmodel 2048 to 4096 px/m equivalent (use smaller tiles: 0.1 to 0.25 m) because it is seen at 0.3 to 0.8 m.
- Box mapping: choose the projection axis by the face normal's dominant component, per face (not per vertex); offset UVs by a per-part random so
  repeated parts differ; seams hide on bevel strips and underside.
- Cylinder/lathe: `u = angle * radius / tile` (arclength, so no stretching at different radii), `v = height or profile arclength / tile`;
  end caps planar. For seams, repeat the first column of vertices with `u+N`.
- Sweeps/pipes: `v = cumulative arclength / tile`, `u = angle * radius / tile`; tapered sweeps use the local radius so texels are
  uniform.
- Verify with a procedural checker material and an automated test measuring the min/max of `|dUV/dpos|` per part (flag > 2x
  deviation from target).

### 7.3 Panel lines, inset/extrude and greeble generation rules

Hierarchy [S35, S36]: primary forms define silhouette; secondary forms (housings, joints, handles, large openings) explain how
masses are built/connected; tertiary greeble and panel work adds fine texture and scale. Practitioners warn that **uniform greeble** is the
most common failure [S36, vendor blog: low weight]; function makes detail believable (how does this panel open, where would a technician reach, how thick is
the housing) [S36].

Algorithm for panelising a planar face `F` (rectangle or convex polygon; our judgement):
```
panelise(F, depth):
  if min_dim(F) < m_min (60..120 mm) or depth > 3: return F as a panel
  choose split axis along the longer dimension (random 25% the other axis)
  ratio r ~ clamp(Normal(0.5, 0.18), 0.28, 0.72)      // avoid exactly half: irregular but plausible
  split F at r; cut a GROOVE strip of width g (1.5..4 mm) depth 1..2 mm between children
  recurse on both children
for each panel: with prob 0.35 offset the face along its normal by +-(0.5..2 mm) (raised/recessed panel)
               with prob 0.12 mark as ACCESS PANEL: inset 1.5 mm, fasteners at corners (4) or edges every 80..150 mm,
                    optional handle or hinge on one edge, optional label decal
               with prob 0.10 mark as VENT: inset 3..8 mm louvres (n=4..12, slope 20 deg) or perforated grille
               leave 40..60 percent of panels plain ("quiet zones")
```
Rules to avoid the toy look:
- Consistent **fastener family** per machine: one head type and size class (e.g. M6 socket cap 10 mm head), spacing 6 to 12 head
  diameters, aligned to panel edges at a fixed inset (1.5 head diameters), hex/Torx heads on access panels, rivets on skins.
- Panel-line direction follows the form (along curvature or along the primary axes), seams cross at T-junctions (not four-way
  crosses), gaps wider where parts move (3 to 6 mm) and tighter on skins (1 to 2 mm).
- **Size distribution** of added features per surface: about 3 to 6 big (>10 percent of the part's width), 15 to 30 medium (2 to 10
  percent), 60 to 200 small (<2 percent; mostly fasteners and seams); counts fall roughly 4x per size step (our judgement).
- **Functional detail**: vents near motors/batteries; cables as swept tubes with clips every 150 to 300 mm, bend radius >= 5x
  diameter, slack loops at moving joints, entering through glands/grommets; hoses end in fittings; hydraulic actuators = barrel +
  rod + two clevis ends with pins, mounted between two pivots on different parts (rod length change plausible); hinges with
  visible pins and stops; hasps and padlock eyes on doors; lifting eyes at the centre-of-mass corners; warning stripes at pinch points.
- **Kitbash library** (all generated in code at two detail levels): hex/socket/pan/countersunk bolt heads, washers, nuts, rivets,
  hinges, latches, handles, vent louvres, grilles, conduit clamps, cable ties, hose fittings, cylinders, struts, brackets (L, channel),
  gussets, lifting eyes, weld beads (a swept wavy ridge mesh along seams), foot plates, antennas, lens bezels, warning stripe decals.
  Placement logic: attach points on faces chosen from edge/seam positions, never in the middle of a clean plane (except labels).

### 7.4 SDF modelling then meshing: when it beats primitive assembly

Use SDFs for organic-mechanical single parts where primitives would show seams and straight rods: armour shells and fairings, drone
fuselage, turret domes and housings, walker hip/knee housings, weapon receivers/grips/handguards, pipe junction collars. Not for
architecture, kit repeats or flat-faced parts with sharp creases. Why it wins: smooth union gives real fillets and blends [S19c],
rounding gives uniform-radius edges everywhere [S19d: `round = sdf - r`], onion gives shells of constant thickness
[`|sdf| - t`], subtraction carves panel recesses and vents, displacement gives engraved/pitted detail, and the analytic
gradient gives perfect normals at every edge.

Building blocks (all from S19c/S19d): sphere `|p|-r`; round box (box with `q=|p|-b+r`, minus r); capsule
(`|p - a - h(b-a)| - r`, h clamped); torus; capped cylinder; round cone; extrusion of a 2D SDF
(`w=(d2(p.xy), |p.z|-h)`, `min(max(wx,wy),0)+|max(w,0)|`); revolution (`d2(sqrt(px^2+pz^2)-o, py)`) = lathe; union `min`, subtraction
`max(-a,b)`, intersection `max`; smooth union (polynomial, k = blend thickness in metres; also returns a material blend factor so
albedo/wear can be assigned per source part) [S19c]; repetition `q = p - s*round(p/s)` for bolt circles/louvres; limited
repetition with clamp. Warning from S19d: twist/bend/displacement break exactness, so keep amplitudes small and use fine voxels.

Meshing options [S24, S23]:
| Method | Vertex rule | Sharp features | Cost/complexity | Verdict |
|---|---|---|---|---|
| Marching cubes | 256-case table, vertex on each sign-change edge | rounds corners; ambiguous cases | table-driven; ~275 ms for the author's JS test | avoid; more triangles, ambiguities |
| Naive Surface Nets | one vertex per surface cell at the mean of edge crossings; one quad per sign-changing edge | bevels/rounds sharp corners | ~124 ms in the same test; simple; fewer, better-shaped quads; can produce non-manifold vertices | **default** for rounded SDF parts (rounding is what we want) |
| Dual Contouring | one vertex per cell at the QEF minimiser of plane equations from edge intersections + normals | preserves sharp features | needs Hermite data (intersection + gradient: we have it from the SDF); solve a small least-squares per cell; truncate singular values < 0.1 and bias to the mass point; vertices can leave the cell -> clamp | use for parts that must keep hard creases (panels, plates cut from SDF booleans) |
| Marching tetrahedra | manifold but ~4x the triangles | n/a | slowest | no |

Practical recipe (our judgement): 1) tight bounding box, voxel size `h = smallest feature / 2` (3 mm for weapon parts, 10 to 20 mm for drones/shells, 40 to
80 mm for large armour); 2) evaluate the SDF on the grid in parallel by z-slabs; skip cells whose bounding-volume distance exceeds the cell
diagonal (bounding-sphere early-out per primitive cuts the cost 5 to 10x); 3) Surface Nets (or DC) -> vertices; 4) vertex normal = normalised
SDF gradient by central differences (6 taps at `eps = 0.5h`; or the 4-tap tetrahedron form, our recollection of Quilez's normals article which was not
read); 5) UVs: none; assign a `triplanar` material or per-vertex projection by dominant axis; 6) vertex colour: material
blend factor from smin, AO via BVH rays, curvature via V-CURV; 7) LOD by QEM (7.8) or by re-meshing at 2x voxel size. Cost guide: 128^3 cells =
2.1 M SDF evaluations; with ~30 primitive evaluations each that is ~60 M primitive evals, i.e. roughly 0.3 to 0.6 s single-threaded, 0.05 to 0.1 s on 8 cores
(our estimates; measure). Run at startup for ~20 hero parts or cache; at 8 cores this fits a loading screen.

### 7.5 Boolean/CSG on meshes (BSP): what it is good for

Algorithm (Evan Wallace's csg.js, read from source [S25]): plane-split a polygon by classifying each vertex with a signed distance
and an epsilon of 1e-5 (coplanar vs front vs back vs spanning); spanning polygons are cut along the plane (new vertices by edge
interpolation). A BSP node keeps coplanar polygons, front and back children. `clipTo` removes the parts of one tree's polygons that
fall inside the other; `invert` flips polygons and swaps children. Union A|B: A.clipTo(B); B.clipTo(A); B.invert(); B.clipTo(A);
B.invert(); A.build(B.polygons). Subtract A-B: A.invert(); then the same sequence, then A.invert(). Intersect: A.invert(); B.clipTo(A);
B.invert(); A.clipTo(B); B.clipTo(A); A.build(B.polygons); A.invert().
Caveats: the first polygon's plane is used at each node (no balancing heuristic), so trees can be deep; every cut splits polygons, which
creates T-junctions and many slivers; coplanar overlaps are handled but precision is the usual issue (1e-5 is for unit-scale solids; scale
your solids to ~1 unit before CSG); output polygons are not welded, normals must be recomputed, and any bevel must happen BEFORE CSG (we
cannot bevel the cut edges afterwards). Verdict (our judgement): not worth adding. Windows and doors in walls are already done with
`wall_boxes`; vents and recesses are better as inset/extrude on the panelised face (7.3); organic cut shapes belong to SDFs (7.4);
convex rocks use half-space clipping of a convex polytope (8.1), which is a much simpler special case of the same plane-split primitive.

### 7.6 Machine design principles (what makes them read as real)

From the hierarchy sources [S35, S36] plus our judgement:
1. **Silhouette first.** A machine should be recognisable as a black shape. 3 to 5 big masses with clear negative space between
   them; vary the thickness profile; avoid constant-width rods.
2. **Three scales of detail** with a visible ratio (7.3). Check by squinting: at 10 m only the primaries read; at 3 m secondaries; at 0.5 m tertiary.
3. **Load paths and joints are visible**: where a limb meets a body there is a large bearing ring or socket; every moving joint
   has a boss wider than the limb (1.3 to 1.6x), axis pins visible, end stops, and a **visible actuator** spanning it.
4. **Taper and mass logic**: heavy parts low and near the centre; limbs thicken toward the load-bearing joint; feet are large pads with
   a contact surface (>= 2x lower-leg diameter) and a visible shock/ankle.
5. **Armour is layered plates over a structure**, not a blob: plates have thickness (3 to 12 mm), overlap with a stepped
   edge, are bolted at corners, show gaps where parts move, and expose a darker inner frame in the gaps.
6. **Cleanliness and wear tell story**: sci-fi but "industrial": satin finish, panel-edge wear, oil at joints, scuffed feet, heat discolouration at exhausts. Material
   zoning: at least 3 materials per machine (painted armour, dark structural metal/polymer, bright bare metal or glass for sensors), small emissive only at sensors/status lights.
7. **Slight asymmetry** (10 to 20 percent of details differ left/right) and mismatched replacement parts avoid mirror-perfect toy symmetry.

Specific fixes seen in the captures:
- **Walker (D11).** Make legs three segments with taper (femur : tibia : tarsus thickness 1 : 0.7 : 0.5, lengths ~1 : 1.1 : 0.6), hip as a large ring
  bearing + housing (diameter 1.5x femur), knee as a clevis block with a pin boss, two hydraulic cylinders per leg (one femur-to-hip, one
  tibia-to-femur) with boots and visible rods, foot as a pad with 3 toe plates and a compliance spring, cable loom running along the front of
  each leg with clips; torso as a layered armour shell (SDF-lofted top shell 7.4, plates beneath), sensor head with bezelled lens ring and brow plate, exhaust
  vents, antenna stubs, ammo/battery pods with latches. Leg thickness near the body must read as structural (>= 0.25 of body height at the hip).
  Reduce leg length relative to the body by 20-30 percent and widen the stance so it reads sturdy rather than spidery.
- **Drone.** Fuselage shell by SDF smooth union of 3 to 5 ellipsoid/capsule volumes, onion-shelled, with panel recesses carved; ducted fans with
  stator vanes, hub, guard ring and a visible motor mount; underside gimbal sensor; landing skid or retractable pads; battery bay with latch lines;
  nav lights; a few cables.
- **Turret.** Base plate with bolt circle (12 to 24 bolts), slewing ring with seal, yoke/cradle, trunnions with end caps, barrel
  with shroud/heat shield, muzzle brake, feed chute and belt, motor and gearbox housings, sensor mast, shield plate with chamfers and bolted edges.
- **Firearms (viewmodel).** Real proportions (rifle length 0.8 to 1.0 m, barrel diameter 14 to 20 mm, handguard and receiver as two separate forms with a
  visible parting line, optic with ring mounts, adjustment turrets, rail slots at a constant pitch (Picatinny is about 10 mm pitch, our recollection),
  controls (selector, charging handle, mag release) at correct places), polymer vs aluminium vs steel material zones, edge wear on
  the high-contact corners, screw heads/pins at 2 to 4 mm, markings as decals; no glowing strips (D10).

### 7.7 Clean sci-fi vs worn industrial

For the cleaner machines (drone, walker, turret) keep paint/finish largely intact but add: tolerance gaps and panel-edge wear, light dust in recesses (cavity), oil/hydraulic
weeping at joints (dark streaks below fittings), heat tint at exhausts, and per-part colour variation (replaced panels). Never leave surfaces perfectly clean: D14.

### 7.8 LOD generation by quadric error metrics

Core algorithm [S20]: for each triangle plane `p = (a,b,c,d)` (unit normal), the fundamental quadric is `K_p = p p^T`; a vertex's quadric `Q` is
the sum of `K_p` over its adjacent faces; the error of placing a vertex at `v` is `v^T Q v` (sum of squared distances to the
planes). Contracting a pair `(v1,v2)` gives `Q = Q1 + Q2`; the optimal target solves the 3x3 system from `Q` (matrix with last row `0 0 0 1` set equal to `(0,0,0,1)`)
when invertible, otherwise the best of `v1`, `v2`, the midpoint. Pairs = edges (plus vertex pairs closer than threshold `t` if you want to merge disconnected
parts: t=0 is plain edge collapse; large t creates O(n^2) pairs and unwanted joins). Keep a min-heap on cost, collapse the cheapest, update
the neighbours' costs (lazy invalidation). Reject collapses that flip a neighbouring face's normal. **Boundaries**: add extra penalty planes through
boundary edges, perpendicular to the adjacent face and heavily weighted (S20 does this for open meshes like terrain). 
**Attributes** [S21]: extend the vertex to `3+m` dimensions (colour m=3, normal m=3, UV m=2); each attribute has a weight; Hoppe's metric measures the attribute
error at the geometric projection, scales the mesh to the unit cube for scale invariance, and uses weight 0.02 for normals; colours weight 1; normals are re-normalised after
the solve; discontinuities (creases, UV seams) are handled by keeping vertex "wedges" separately. **Practical settings from meshoptimizer** [S22]: weld vertices first; pass
normals and colours with weight ~1 (the doc's reading: change of 1/weight in attribute over distance d counts like a position move of d), UVs with weight 10 to 100 (or `1/sqrt(avg UV area)`);
target error is relative to the mesh extents (1e-2 = 1 percent); use border locking to simplify chunks independently without cracks; **meshes with faceted/hard normals have
many attribute seams and can get stuck**: either use permissive seam collapses with attribute weights or protect UV seams; remove tiny disconnected components (prune) for isosurface
output; lock a vertex flag for what must survive. 
**Our policy:** (1) kit parts and machines: LOD from the generator (`detail` argument: fewer bevel segments, drop tertiary then secondary details, swap kitbash bolts for
normal-map dots), because decimating bevelled hard-surface geometry creates shading artefacts; (2) terrain chunks (already stride-based), SDF meshes, merged static
meshes, rocks: QEM with attributes (position + normal + colour/AO; UV if present), borders locked for chunk seams; (3) select LOD by
projected error: `err_px = err_world * viewport_height_px / (2 * dist * tan(fov/2))`, pick the first LOD with `err_px < 1 to 2` (our formula); (4) add hysteresis of 10 percent to avoid popping, optional dither-fade over 0.25 s.

### 7.9 Vertex AO and curvature baking

- **AO**: per vertex, 32 to 64 cosine-distributed rays against the BVH (existing); apply a max distance (0.5 to 2 m for contact AO) and a small bias along the normal; two-sided for
  thin shells; store in vertex alpha. Problem: vertex AO needs vertex density; large planar faces have vertices only at corners, so contact darkening
  at wall bases is lost (D13). Fix: an **AO subdivision pass** that splits triangle edges longer than 0.25 to 0.5 m wherever geometry exists within 1 m (adaptive), or bake AO into a
  low-resolution texture (second UV set) for the few big hero surfaces. Level scale: a coarse scene SDF (0.25 m voxels) lets any vertex estimate AO with ~5 SDF taps along its normal:
  `ao = 1 - sum_i 2^-i * max(0, (i*step - sdf(p + n*i*step))/(i*step))` (our recollection of the standard SDF AO trick; not from a read source).
- **Curvature**: V-CURV (3.8) from dihedral angles; keep a signed value: convex positive. The convex part drives edge wear; the concave part drives dirt.
- Bake order per mesh: weld -> normals (weighted) -> tangents -> AO -> curvature -> (colour variation `rnd`) -> LOD generation (attributes carried).

## 8. Rocks, cliffs and dead vegetation brief

### 8.1 Fractured rock that does not look blobby

Source status: the open material on procedural rocks that we could read is thin (S41 is snippet-level: Houdini cliffs via Voronoi shatter, then rotate the chunks
to build ledges and add noise to break the silhouette; a paper builds rocks from Voronoi cells with a parametrised anisotropic distance). The recipe below is
(our judgement) assembled from those ideas and from the plane-split primitive in S25.

**Convex fractured rock (boulders, outcrops):**
```
start: icosphere/box polytope, radius R, scaled (1, 0.6..1.0, 0.8..1.3)
planes (clip with half-space clipping: for each plane, clip every polygon, then cap the opening with a new polygon):
  - bedding set: 2..5 planes, normal = up +- tilt(<= 6 deg), spacing heavy-tailed (0.15R..0.6R)  -> flat tops, ledges
  - joint set A: 3..6 planes, normals in the XZ plane at angle thetaA, jitter +-8 deg
  - joint set B: 3..6 planes, normals at thetaA + 90 deg +- 15 deg
  - spall/random: 2..6 planes at random normals, offset 0.65..0.95 R from the centre (rounds corners, makes facets uneven)
then per-face: tessellate to ~5 x 5, displace along the normal by fbm (amp 1..3 percent of R) + ridged noise;
per-edge: bevel/round with variable radius (0.01..0.06 R: weathered corners round more, fresh breaks stay sharp)
shading: crease angle 25..35 deg for facets; smooth within displaced faces; vertex AO; vertex colour = strata palette by world y + dust on up-facing
```
Why this reads as fractured rather than blobby: facets are flat with planar families that repeat across rocks, so rocks in a scene "agree" about bedding
and joint orientation (use the same set angles for a given outcrop), corners are sharp or chipped but not uniformly rounded, and displacement is small relative to the planes.

**Voronoi shatter (piles, talus, cliff buttresses):** seeds Poisson-distributed with anisotropic distance (stretch x, z by ~2 relative to y so chunks are wider than tall
for sedimentary rock); each cell = a box/polytope clipped by the bisector plane between its seed and each neighbour (same half-space clip); shrink each cell 1 to 2 percent (visible
gaps), rotate each chunk about its centre by +-3 to 8 degrees and offset it +-2 percent to create ledges and uneven stacks (S41 idea), randomly drop 5 to 15 percent. For loose scree: cells of
3 to 40 cm (log-normal), 6 to 12 faces each: cheap, convex, then drop onto terrain with the physics engine and keep the settled pose (resting on a large face).
LOD: 12 to 40 triangles (convex facets only) far; 200 to 800 subdivided+displaced mid; 2 to 4 k near. All three from one generator with a `detail` parameter.

### 8.2 Cliffs

- A heightfield cannot overhang; the existing terraced cliffs read as bacon strips (D8). Keep the terraced field for the mass, then add a **cliff kit** along slopes > 55
  degrees and at terrace lips: large fractured slabs, buttresses and leaning blocks (8.1) partly embedded in the face, strata aligned to world y bands so colours continue
  between mesh and terrain (6.6), overhangs where soft bands recede.
- Per-stratum hardness drives the profile (hard = ledge, soft = recess + talus); add vertical joint cracks as shallow grooves in the height and as darker lines in colour;
  lateral breakup so erosion lobes are not repeated (domain warp along x + variable lobe size).
- Talus apron: scree density from the slope band 25 to 38 degrees at the cliff foot (the angle of repose; our judgement, not from the sources read) with sizes decreasing
  with distance from the face (large blocks stay near the cliff); chutes where `flow` is high.
- Material: 4.7 (per-band palette, laminations, varnish streaks) + macro map (6.5).

### 8.3 Scree and rubble placement

Sizes power-law (many small), rest pose by physics settle, sink 10 to 40 percent into the ground, contact AO + skirt (6.8), clusters via Neyman-Scott around
parents (3.2 O-SCATTER-CLUSTER), density from `slope`, `flow`, distance to cliff; keep-out masks for roads/pads (Horizon/Wildlands practice [S16, S15]).

### 8.4 Dead trees and dry shrubs (branch growth)

**Space colonization** (Runions et al. 2007; primary paper not read, S37 gives the base algorithm in summary and we add our recollection, flagged):
1. Sample `N = 300..1500` **attractor points** in an envelope volume (for a dead desert tree: a sparse, tilted, truncated crown, plus extra attractors biased
   toward one side for wind-sculpting; for shrubs: a low flattened ellipsoid).
2. Seed **nodes**: a trunk spine (vertical or leaning, 1 to 3 m, node spacing `D`).
3. Iterate: each attractor is associated with the nearest node within the **influence radius** `ri`; each node with attractors computes
   `dir = normalize(sum_a normalize(a - node))`; add a child at `node + D * dir` (optionally `dir += g*(0,-1,0)` for droop, `+ up` for phototropism, plus jitter); remove any attractor
   within the **kill radius** `rk` of any node; stop when no attractor is active or after an iteration cap [S37: unit-length branches, point removed when a branch enters its
   kill radius; process ends when points run out]. Typical (our recollection): `rk` a little larger than `D`, `ri` 5 to 15x `D` (large `ri` = straighter, longer reaching branches).
4. **Thickness** by the pipe model from tips to root [S37: girth accumulates from branch tips towards the root]: `r_parent^n = sum r_child^n`, tip radius 3 to 8 mm; the exponent n=2
   to 3 is our recollection (not verified).
5. **Dead look**: truncate 20 to 30 percent of terminal twigs (splintered ends: cap with a few jagged triangles), 1 to 3 broken stubs, no leaves, bleached silver-grey bark
   (4.6 colours: 105,100,95 mid, with darker cracks), root flare at the base (radius x1.5 to 2.5 over the first 0.3 m with ridges), burls and a bark twist (spiral grain 5 to 20 degrees).
6. **Mesh**: sweep tapered tubes (existing `sweep`) with parent-transported frames; sides 6 to 8 near, 3 to 4 far; add a **fork collar** (a short flared cone, radius x1.15) at each junction
   so branches do not look glued on; UVs: `u = around`, `v = arclength / 0.3 m`, texture is longitudinal bark fissures (stretched 4:1 along v), world-space grunge for variation.
7. LOD: far = trunk + primary branches only (cull thin twigs, widen the rest); at 150 m+ a simple imposter/cross-quads (later).
The existing golden-angle `Grow::branch` is fine for the rhythmic look; space colonization produces the irregular, envelope-controlled dead-tree silhouette that golden-angle
trees lack, and it can respect obstacles (stay out of rock volumes).

**L-systems** ([S42] Algorithmic Beauty of Plants not read): useful for regular plants (yucca, ocotillo, cacti, tumbleweeds): stochastic rules like `F -> F[+F]F[-F]F` with angles 20 to 35 degrees, scale
0.6 to 0.8 per level, tropism; our judgement: use space colonization for trees/shrubs, L-systems only for rhythmic desert plants.

**Dry shrub (sage/creosote-like):** 30 to 70 stems from a ground-level base radiating up and outward; 2 to 3 branching levels using the golden angle azimuth (existing); small leaf cards (clusters of 3 to
5 cross quads with an alpha-tested procedural leaf texture) in a muted grey-green (100,105,80) with dead brown stems visible; `wind` vertex alpha. Dead brush: leafless, brittle, dense twigs.
Dry grass tufts: crossed card quads with a procedural blade-cluster alpha texture in straw colours (180,160,110) with dark bases.

## 9. Set-dressing rules (removing the "empty slab" look)

Sources: The Level Design Book environment-art chapter [S31], Horizon/Wildlands density-driven placement [S16, S15], plus our judgement.

1. **Art pass order** [S31]: massing and palette first; small detail (pebbles, grunge marks) last; and re-check readability after set dressing accumulates because clutter can hurt how
   the player reads the space. Keep gameplay-critical shapes (cover, enemies, interactive props) readable from distance; keep busy detail low-contrast against the base.
2. **Cluster, do not scatter** [S31]: build natural/man-made groups by placing one object, then duplicating with shrink/rotate/offset, in asymmetric fractal arrangements; group by proximity,
   similarity and implied connection. Numbers (our judgement): clusters of 3 to 7 with one hero (largest) and 2 to 5 satellites at radius 0.3 to 1.5 hero-sizes; empty gaps of 2 to 6 clusters wide
   between clusters; avoid even spacing.
3. **Clutter gradient**: clutter density `d(x) = d0 * exp(-x/L) * gate_noise`, with `x` = distance to the nearest wall/edge/obstacle, `L` = 1.0 to 2.5 m for debris, 0.3 to 0.8 m for weeds/dust ridges;
   density rises again at corners (two walls: product of both). In open areas, density from low-frequency gates only (sparse). Use Horizon's pipeline: density maps built from logic over world maps,
   discretised by dithering thresholds, layered dithering to avoid overlaps [S16].
4. **Edge dressing where surfaces meet** (the strongest anti-"floating object" cue): at every wall/slab and prop/ground junction add: a dirt/sand wedge (5 to 30 cm) and AO strip, a
   cleaner/darker "tide line" band 10 to 40 cm up the wall (splash), weeds/grass tufts in cracks and along walls (sparse, 20 to 40 cm), gravel apron, drip stains below edges and
   ledges, cable clips/conduits along wall-ceiling lines, joint sealant lines, curbs or bollards where vehicles meet buildings. Bury bases 3 to 10 cm (6.8).
5. **Break up large planes** (D7): slab joints every 3 to 5 m with sealant strips and corner spalls; per-slab tone/heave; patches; cracks that start at corners and joints; oil and fluid
   stains in parking/work zones; tyre marks along lanes (decal strips with a repeat-free random start); painted range lines, numbers, hazard chevrons and arrows with worn paint
   (aggregate-height-driven loss, 4.10); drains with grates and gutters (a sunken strip + slope), manhole covers, bollard bases, floodlight pole bases, bolted baseplates, expansion
   gaps against buildings, puddle-stain rings, sand drifts accumulated in lees (wind map) and against obstacles, tumbleweeds trapped against fences.
6. **Walls and roofs**: plinth/base course in a different material, string course or drip edge, window sills with stains below, roof membrane with seams, parapet cap, gutter + downpipe with a
   rust streak, vents, conduit, junction boxes, antennas, access hatches, stencilled numbers; one asymmetrical "ugly" addition per building (a patched wall, a tacked-on shed or tank).
7. **Prop grouping logic** (our judgement for a proving ground): target stands with impact-chewed berms and spent brass; sandbag walls in 3 courses with settling; tyre walls; barrels in rows
   with 1 or 2 tipped (physics-settled); pallets with crates and tarps; container yard with staggered rows, forklift lanes, a container on its side or half open; fuel drums near generators; cable
   spools; floodlight poles with cable runs to a junction box; warning signs on posts, one fallen; scorched concrete near launchers.
8. **Settle by physics**: drop loose props through the physics engine at generation time and keep the rest pose, so piles obey gravity (our judgement; the engine has the physics).
9. **Storytelling** (abandoned automated range): direction of wind consistent everywhere (drifts, leaning weeds, streak direction); wear concentrated at working zones (path wear lines
   between bunkers, hatch handles, ladder rungs polished); machines have parking pads with oil stains; unfinished/abandoned items (open crate, dropped tools, a ladder against a wall).
10. **Hero assets sparingly, mundane props not over-designed** [S31]: do not give every barrel a unique story; give one landmark per sightline (tower, radar dish, crater, wrecked drone).
11. **Colour and value** [S31]: avoid heavily saturated base colours so lighting can shift them; keep materials similar in value except where emphasis is wanted; floors darker than walls
    helps hierarchy; make each material read as distinct from 50 m (wood still looks like wood). Our palette: muted ochres, greys and faded olive/sand paints, a few accent colours (hazard
    yellow, range red) used small and faded.

## 10. Gaps (what could not be found or verified) and recommended build order

### 10.1 Not read / not verified (do not base decisions on these without checking)
- **Adobe Substance 3D Designer node documentation** (Slope Blur, Directional Warp, Curvature, AO HBAO, Flood Fill, Histogram Scan, Edge Wear): all 403. Operator behaviour in section 3 is reconstructed
  from the Edge Damage tutorial [S32], the Painter Metal Edge Wear docs [S33] and search summaries; exact node algorithms (e.g. their curvature kernels) are our reconstruction. Edges and constants marked (our judgement).
- **Ben Golus's triplanar article** [S10] (403/Cloudflare). The triplanar normal swizzles in 6.4 are cross-checked against Barre-Brisebois/Hill whiteout [S9] and a code gist that credits Golus [S11], not read first-hand.
- **Heitz and Neyret 2018 and Deliot and Heitz 2019** [S7, S8]: not read; only Mikkelsen's adaptation [S6] (read in full) is specified. If contrast preservation turns out to be insufficient for albedo, the
  histogram-preserving variant (Gaussianise at generation time, since we author the textures; blend in Gaussian space with variance-preserving weights; inverse LUT) is the known fix; details need the paper.
- **GDC talks**: Far Cry 5 terrain [S15b], Ghost Recon Wildlands terrain [only the 80.lv interview was read], Journey sand [S17b] (GDC Vault; Zucconi's series blocked). The sand constants in 5.6 come from a third-party reconstruction.
- **Runions et al. space colonization** [S37b] and **Algorithmic Beauty of Plants** [S42]: host not resolvable; space colonization is described from a secondary paper plus recollection; pipe-model exponent and
  the `ri`/`rk` ratios are recollection.
- **Weathering literature**: Merillou/Ghazanfarpour survey [S39] paywalled; Dorsey/Hanrahan [S43] not located; Table I of the Context-Aware Textures paper [S27] was the substitute (it lists drivers, not formulae).
- **Polycount wiki** (texel density, bevel/hard-edge shading) [S40]: connection refused. Texel-density and bevel numbers are (our judgement).
- **Blender Weighted Normal manual** [S26]: only search snippets.
- **Procedural rock literature** [S41]: blocked or snippet-level; section 8.1 is our assembly.
- **ISO 668/1496 container corrugation and fitting dimensions**: unverified (one manufacturer sheet seen via snippet). Also unverified: Picatinny pitch, ring spacing numbers for wood, aggregate size/coverage for asphalt, ripple wavelength/height (S18 gives
  the physics and the relation to reptation length, not centimetre values), angle of repose for talus, desert-varnish colour. All are marked (our judgement)/recollection in the text.
- **Artist breakdowns on 80.lv were thin**: the concrete, rust and metal articles gave layer lists but almost no mask drivers or numbers; the mask logic in section 4 is therefore from the weathering literature [S27] and our judgement.
- **No Arc 140V performance data**: shader costs are fetch counts, not timings; measure (hex-tiling and triplanar) before committing.
- Not covered at all: hair/organic characters, water, snow, cloth simulation, interior decoration, vehicle design references, UV unwrap algorithms for arbitrary meshes (we only specify metric box/cylinder rules).

### 10.2 Suggested build order (highest payoff per effort first), our judgement
1. Height-first material pipeline + derived masks (O-CURV, O-AO, O-EDT, O-GATE, O-STREAK, O-HEIGHTBLEND) and the albedo/roughness range test (4.0). Re-do concrete, corrugated steel, rust with the recipes (D1-D6).
2. Shader overlay stack (5.4: macro, dust, skirt, vertex wear) + vertex attributes V-AO/V-CURV/V-GROUND (3.8). This alone fixes much of the "box with a texture" read and the floating-prop look.
3. Terrain: driver maps (6.1), macro colour map (6.5), height-based blending (6.3) with weight distortion, hex-tiling on ground layers (5.3), sand shader (5.6).
4. Weighted normals + variable bevels in the kit (7.1); panelisation + kitbash greebles (7.3); redesign the walker/drone/turret by 7.6.
5. SDF meshing path (7.4) for shells; QEM LOD for terrain/SDF meshes (7.8).
6. Rock kit with plane-clipping fracture + cliff kit (8.1, 8.2); space-colonization dead trees (8.4).
7. Decal atlas + set-dressing rules + physics settle (5.5, 9).

### 10.3 Candid note on what procedural-only can reach
Procedural synthesis can reach convincing, grounded realism for hard-surface, weathered concrete/steel, sand and rock at gameplay distances, because the causes of
wear are algorithmic (height, curvature, occlusion, gravity, clustering) and the sources above show industry material authoring works exactly that way. It will fall short
on: organic variability of real photographs at 0.5 m (the micro-detail "mess" of real soil, vegetation, fabric), fine specular/sheen behaviour that needs a richer BRDF than the metal-roughness model
(anisotropic brushed metal, cloth sheen, clear coat), hand-sculpted hero rock/cliff forms and hero characters, true silhouette variety of organic plants, and photographic imperfections such
as colour noise in dirt. Expect "stylised-realistic, grounded" quality in most views rather than photogrammetry-level close-ups; the first-person viewmodel and close-up props are the
hardest places to hide it.
