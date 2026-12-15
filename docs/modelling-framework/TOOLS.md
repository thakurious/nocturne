# Tools

Surveyed 14 December 2026. Stars and last-push dates are from the GitHub API that day; licences were read from
the repository or the model card, not guessed. "Verdict" is for this specific machine: an Intel Core Ultra 7
258V laptop with Arc 140V integrated graphics, no NVIDIA GPU, 30 GB of shared memory, and Google Colab credits
available but not to be spent without approval.

## Image and mesh generation

| Tool | URL | Licence | Hardware | Maturity | Quality notes | Verdict |
|---|---|---|---|---|---|---|
| TRELLIS.2 | github.com/microsoft/TRELLIS.2 | MIT | NVIDIA, 24 GB minimum, tested on A100 and H100. 512³ in ~3 s, 1024³ in ~17 s, 1536³ in ~60 s on an H100. CUDA extensions (nvdiffrast, flexgemm, cumesh) | 13,684 stars, pushed 2026-07-10. Paper 2025-12-16. 4B parameters | Handles open surfaces, non-manifold geometry and internal structure via its O-Voxel representation. Outputs base colour, roughness, metallic and opacity, so PBR comes out directly. Best open image-to-3D found | **Use, on Colab.** The licence is clean and the quality is the best available openly. An L4 (24 GB) should run the 512³ tier; an A100 is safer for 1024³. Not portable to the Arc GPU |
| TRELLIS (first version) | github.com/microsoft/TRELLIS | MIT | NVIDIA, 16 GB, CUDA 11.8 or 12.2 | 14,557 stars, pushed 2026-10-27 | Superseded by TRELLIS.2 for quality. Its own README warns that text-conditioned generation is less detailed than image-conditioned | Skip in favour of TRELLIS.2 |
| PartCrafter | github.com/wgsxm/PartCrafter | MIT | NVIDIA, tested on H20. Torch 2.5.1, CUDA 12.4 | 2,552 stars, pushed 2026-04-16. NeurIPS 2025 | Generates several semantically separate meshes from one image in one pass, which matters because game assets need separate moving parts. Trained on Objaverse renders, so real photographs benefit from a style-transfer step the README documents | **Use for machines and weapons**, where part separation is the difference between a prop and a rig. Colab only |
| Direct3D-S2 | github.com/DreamTechAI/Direct3D-S2 | MIT | 10 GB at 512³, about 24 GB at 1024³ | 1,316 stars, pushed 2025-09-26. NeurIPS 2025 | Sparse-volume generation at high resolution. The README advises against using the 512 tier, calling its quality noticeably lower | Backup for shape-only generation when TRELLIS.2 is too heavy |
| Sparc3D | github.com/lizhihao6/Sparc3D | SPDX `NOASSERTION` — not verified as usable | NVIDIA | 1,365 stars, pushed 2025-06-16 | 1024³ sparse VAE aimed at sharp features. Promising for hard surfaces, but the licence is unclear and the README is thin | Watch. Do not ship output until the licence is read and permits it |
| TripoSG | github.com/VAST-AI-Research/TripoSG | MIT | NVIDIA, 8 GB minimum | 2,008 stars, pushed 2025-04-18 | Shape only, no texture. The character survey judged it the most practical high-detail shape model | Reasonable shape source when 8 GB is all that is available. Weaker than TRELLIS.2 |
| Step1X-3D | github.com/stepfun-ai/Step1X-3D | Apache-2.0 | 27 GB and 152 s for geometry plus texture | 910 stars, pushed 2025-09-08 | Open weights, geometry and texture. Its texture baker reuses Hunyuan3D's rasteriser code | Viable alternative to TRELLIS.2 where an Apache licence is preferred. Colab A100 |
| TripoSR | github.com/VAST-AI-Research/TripoSR | MIT | Modest, CPU fallback exists | 7,668 stars, pushed 2026-06-04 | Fast and low quality. The character survey calls it a baseline only | Skip for anything shipped |
| InstantMesh | github.com/TencentARC/InstantMesh | Apache-2.0 code; its Zero123++ dependency is restricted | NVIDIA | 4,642 stars, pushed 2025-01-03 | Multiview to mesh. Outdated relative to the 2025 models | Skip |
| Hunyuan3D 2.1 | github.com/Tencent-Hunyuan/Hunyuan3D-2.1 | Tencent community licence | Shape 10 GB, texture 21 GB, both 29 GB | 4,735 stars, pushed 2025-10-17 | The strongest PBR texture model in its own published comparison, and the licence forbids using or displaying the output in the EU, UK and South Korea | **Do not use.** The restriction is on the output, so it cannot be designed around. The model card also sets `extra_gated_eu_disallowed` |
| Hunyuan3D 2.5 | arXiv 2506.16504 | Closed | Unknown | Paper 2025-06-19. No public weights: the repository 404s and Hugging Face has no model | Reports a 10B-parameter shape model and better detail than 2.1. Unavailable | None |
| Hunyuan3D-Omni, Studio, Buffalo | arXiv 2509.21245, 2509.12815, 2608.02711 | Closed or restricted | — | Papers only, Sep 2025 to Aug 2026 | Omni adds point-cloud, voxel, box and pose control; Studio describes part generation and semantic UVs; Buffalo adds editing. All interesting, none usable | Watch for an open release |
| SF3D and SPAR3D | github.com/Stability-AI | Stability community licence | NVIDIA | Pushed 2025-01 and 2025-05 | Fast reconstruction with illumination removed. Free only under 1,000,000 USD annual revenue and requires registration | Skip. The registration and revenue cap are not worth it given TRELLIS.2 is MIT |
| Meshy, Tripo, Hyper3D Rodin | Commercial services | Paid, closed | Their cloud | Integrated into the Blender MCP as of its Dec 2026 README | Unknown; no technical documentation was read | Only if a budget is approved. Not recommended while MIT options exist |

## Artist-topology generators

| Tool | URL | Licence | Hardware | Maturity | Notes | Verdict |
|---|---|---|---|---|---|---|
| MeshAnything V2 | github.com/buaacyw/MeshAnythingV2 | Not confirmed (no licence file fetched; SPDX `NOASSERTION`) | ~8 GB, ~45 s on an A6000 | 1,073 stars, pushed 2025-04-28. ICCV 2025 | Produces meshes that look hand-modelled, but is capped at 1,600 faces and needs a clean input. Far too coarse for a hero weapon, plausible for a background prop | Not for hero assets |
| Meshtron | arXiv 2412.09548 | No repository found | — | Paper 2024-12-12 | Claims up to 64K faces at high coordinate resolution, which would be the first artist-mesh model in the useful range | Watch. Unusable today |
| TriFlow (mesh) | arXiv 2606.20131 | No code verified | — | Paper 2026-06-18 | Generates topology as a vector field over a surface | Watch |
| LATO.2 | arXiv 2607.10623 | No code verified | — | Paper 2026-07-12 | Factorises vertex flow from connectivity flow | Watch |

The practical reading: topology quality still comes from modelling the low-poly deliberately (pipeline A, stage
A3), not from a generator. The generators that output good surfaces output bad topology, and the ones that
output good topology are capped at prop-level face counts.

## Texture, bake, retopology, LOD

| Tool | URL | Licence | What it does | Verdict |
|---|---|---|---|---|
| Hunyuan3D-Paint | inside Hunyuan3D-2.1 | Restricted, as above | Best published open PBR painter | Excluded by licence |
| Blender baking | blender.org, already installed (5.3) | GPL | Normal, AO, curvature and material-ID bakes; the stealth-game pipeline already drives it | **Use.** This is the bake stage |
| xatlas | github.com/jpcy/xatlas | MIT | Automatic unique UV generation, the same lineage as The Witness's unwrapper. 2,655 stars, pushed 2024-06-16 | **Use** for generated meshes that arrive without usable UVs |
| meshoptimizer | github.com/zeux/meshoptimizer | MIT | Simplification, vertex-cache optimisation, clustered LOD, gltfpack. 9,497 stars, pushed 2026-12-13 | **Use** for decimation and LOD. Has a Rust port worth knowing about for the kit |
| Instant Meshes | github.com/wjakob/instant-meshes | BSD-style | Field-aligned retopology. 6,346 stars, last push 2022-01-03 | Use if quad output is wanted; otherwise Blender's remeshers are enough |
| QuadriFlow | github.com/hjwdzh/QuadriFlow | SPDX `NOASSERTION`, last push 2019-12-07 | Quad remeshing | Skip. Unmaintained and licence unclear |
| Meshroom | github.com/alicevision/Meshroom | MPL for its libraries, mixed | Full photogrammetry pipeline from photographs. 13,167 stars, pushed 2026-12-14 | Use to scan real objects when Poly Haven has no equivalent. CPU-heavy, runs locally |

## CAD kernels and code modelling

| Tool | URL | Licence | What it does | Verdict |
|---|---|---|---|---|
| build123d | github.com/build123d/build123d | Apache-2.0 | Parametric BREP modelling in Python on Open CASCADE. Real fillets, chamfers, drafts, lofts, booleans. 4,116 stars, pushed 2026-12-14 | **Use for pipeline A.** CPU only, scriptable, no GPU. This is the tool that removes the box look, because a fillet between two joined solids is exactly the operation both current codebases lack |
| CadQuery | github.com/CadQuery/cadquery | SPDX `NOASSERTION` (Apache-2.0 claimed in its docs, not re-read) | The same kernel with a different, older API. 6,292 stars, pushed 2026-12-13 | Use if build123d resists. Otherwise build123d |
| Open CASCADE | github.com/Open-Cascade-SAS/OCCT | LGPL-2.1 | The kernel under both. 3,288 stars, pushed 2026-12-13 | Pulled in as a dependency, not used directly |
| forma 0.4.6 | local, `/data/gamedev/tools/forma-v0.4.6` | — | Fast boolean modelling: boxes, cylinders, extrusions, lofts, sweeps, bevels by edge class, shells, UVs, decimation, glTF export, and a deterministic linter | **Keep for blockouts, kits and iteration.** Its bevel is per edge class with one width, and it cannot fillet a join between two solids. That ceiling is structural |
| Blender 5.3 Python | local | GPL | Everything forma cannot do, slowly. The bevel tool supports width, segments, profile shape, hardened normals and mitre types, per the manual | **Use for A3–A5**, driven by script or by the MCP |
| The Rust kit | `crates/kiln_procgen/src/meshkit` | — | Runtime-seeded assemblies from primitives, with bevels, sweeps, lathes, greebles and crease shading | **Keep for pipeline C.** It is the right tool for buildings, props and variation, and the wrong final tool for a held weapon |

## Procedural worlds

Infinigen (github.com/princeton-vl/infinigen, BSD-3-Clause, 7,579 stars, pushed 2026-12-09) generates
photoreal indoor scenes, natural landscapes and articulated assets procedurally. It is a reference for how far
procedural geometry goes, and a possible source of vegetation and rock methods. It is not a drop-in: its
outputs are Blender scenes, and adopting it wholesale would replace both projects' existing world pipelines.
Verdict: read its asset generators before writing a new rock or plant generator; do not migrate to it.

## Agent tooling

The Blender MCP server `ahujasid/mcp-for-blender` (GPL-3.0, 38,917 stars, pushed 2026-12-14) connects a
language model to a live Blender. Its useful tool is `execute_blender_code`; its `generate_3d` tool calls
Tripo, Hunyuan, Rodin or Meshy, which this framework rejects on licence grounds, and its asset search imports
Poly Haven directly, which is worth using. A local 1.0.3 build already exists under the tools directory.

BlenderAlchemy (arXiv 2404.17672, 2024) showed that pairing a vision-model editor with a vision-model evaluator
beats editing blind, and that giving the evaluator a generated reference image helps. BlenderGym
(arXiv 2504.01786, 2025) showed the limit: even the best vision-language models fail graphics edits that a
person finds easy, and the verifier model is a weak link. 3D-GPT (2023) and SceneCraft (2024) generate
Blender code from text for scenes, not for detailed assets.

Verdict: use the MCP to drive pipeline A's Blender stages, but gate on the numeric checks, not on the model's
opinion of its own render.

**blender-claude-skill** (`MartinRapcan/blender-claude-skill`, MIT, 4 stars, pushed 2026-11-13; S2.40) is an
agent skill, not a tool with a model inside: Markdown rules plus five Python helper modules that make an
agent's headless Blender scripts dependable and less primitive-looking. What it adds to this framework:

- **Scripting rules** that remove the usual failures of generated Blender code: build through `bpy.data` and
  `bmesh` rather than context-dependent operators, run with `--factory-startup --python-exit-code 1`, a table of
  4.x calls that break on 5.x. This is the layer every Blender stage in pipelines A and B runs on.
- **Assembly by attachment with an audit** (`assembly.py`): each part is placed in a frame taken from its
  parent, and `audit()` lists floating parts, coplanar overlaps and inside-out meshes before anything is
  rendered. That is a numeric gate of the kind RUBRIC.md asks for, already written.
- **Detailing from a reference** (`references/detailing.md`, `detail_kit.py`): a written breakdown before any
  code, a detail budget from on-screen pixel size, blockout first, then geometry at three scales, per-part
  material variation and wear, and lighting that shows relief. Its stated starting point is the same diagnosis
  as DIAGNOSIS.md: generated scenes default to primitives with one flat material under flat light.
- **Self-checking renders** (`boilerplate.py`): `verify_render()` flags black, blown-out, flat, empty or
  cropped images and `render_views()` makes a four-angle contact sheet for the vision review.

Limits: it is a small, young community project from one author; its helpers build detail out of bevelled
primitives, panel lines and greebles, so on its own it sits in pipeline C's territory and does not give the
real fillets of pipeline A's CAD stage; its bundled kits lean towards architecture and scenes; and nobody has
yet judged a hero asset made with it here.

Verdict: install it as the house style for every scripted Blender stage (cleanup of generated meshes in B, the
bake and render stages of A, turntables for review), and try its detailing workflow as a second route to
pipeline C assets authored in Blender instead of the Rust kit. Keep the framework's own gates on top.

## Scan libraries

Poly Haven (polyhaven.com/license) and ambientCG (ambientcg.com/license) both publish assets under CC0: any
use, commercial included, no attribution required, redistribution permitted. Poly Haven states this covers its
HDRIs, textures and models and that the works are made or bought by its staff. Between them they cover most
mundane props, materials and all the HDRIs a project needs. Verdict: **search here before modelling any crate,
barrel, pallet, rock, fabric or ground surface.**

## The recommended toolchain

1. **Reference**: a text dimension sheet, photographs, and Poly Haven for surfaces.
2. **Blockout**: forma, as now.
3. **Hero high-poly**: build123d on CPU, locally.
4. **Low-poly, UV, bake, texture**: Blender 5.3, scripted to the blender-claude-skill rules (S2.40), with xatlas
   and meshoptimizer available.
5. **Background props**: TRELLIS.2 on Colab, cleaned up locally.
6. **Part-separated machines**: PartCrafter on Colab, then the same cleanup.
7. **Runtime-varied content**: the Rust kit, with the C1–C6 changes from the framework.
8. **Review**: numeric gates always, rubric scored by a vision-capable reviewer.

## Cost per asset

Rough, and meant for planning rather than budgeting. Colab figures assume an L4 or A100 session and count only
GPU time, not setup.

| Route | Human or agent time | Colab compute | When |
|---|---|---|---|
| Pipeline A, held weapon | 1–2 focused sessions | None | The rifle, any hero prop |
| Pipeline A, machine | 2–3 sessions | None | The walker, if built properly |
| Pipeline B, one prop | Under an hour including cleanup | Minutes of GPU, well under 1 compute unit | Background props in batches |
| Pipeline C, rework of an existing generator | Hours, mostly editing radii, profiles and joins | None | Buildings, props, the kit |
| Pipeline D, a scanned prop | Minutes | None | Whenever a scan exists |

The expensive asset is the one seen up close. Everything else should be cheap on purpose.
