# Sources

Looked up on 14 December 2026. Status is what this research run actually did with the page.
"READ fully" means the text was fetched and read end to end (images inside it were not viewed).
"READ partly" means only the cited sections were read. "NOT READ" means the page was not fetched,
and nothing in the framework depends on it.

Local documents were read as text. No render, screenshot or binary mesh was opened.

## S1 — Local documents (the evidence base)

| ID | Document | Status |
|---|---|---|
| S1.1 | forma 0.4.6 language specification, printed by `/data/gamedev/tools/forma-v0.4.6/bin/forma spec` and `forma spec --topic` for deform, curves, uv, remesh, scene | READ fully |
| S1.2 | `/data/gamedev/forma-trial/rifle.forma` (54 lines) and `pistol.forma` (38 lines) | READ fully |
| S1.3 | Kestrel Range mesh kit: `crates/kiln_procgen/src/meshkit/prims.rs` (bevel box, lathe, sweep, extrude), `part.rs`, `kit/weapons.rs` (rifle), `kit/machines.rs` (walker, lines 224–300), `kit/greeble.rs` | READ partly |
| S1.4 | `docs/guide-notes/procgen-meshkit-level.md` — the mesh-kit author's own notes, including the explicit statement that hard-surface modelling had no guide in the library | READ fully |
| S1.5 | `docs/references/materials-terrain-modelling.md`, sections 2, 7, 9 and 10 — an earlier research brief this framework builds on and does not repeat | READ partly |
| S1.6 | stealth-game `docs/weapons-plan.md` | READ partly (goal, build recipe, decisions, VX-9 status) |
| S1.7 | stealth-game `docs/asset-pipeline.md`, sections on the bake stage and the quality bar | READ partly |
| S1.8 | stealth-game `docs/environment-benchmark.md`, opening | READ partly |
| S1.9 | stealth-game `docs/colab-building-pipeline.md` | READ fully |
| S1.10 | stealth-game `docs/characters-research.md` (2026-12-08 licence and hardware survey) | READ fully |

## S2 — Tool repositories and model cards

All GitHub facts (stars, last push, licence SPDX) come from the GitHub REST API on 2026-12-14.

| ID | What | URL | Status |
|---|---|---|---|
| S2.1 | microsoft/TRELLIS.2 README (4B image-to-3D, O-Voxel, PBR, H100 timings, 24 GB NVIDIA requirement, MIT) | https://github.com/microsoft/TRELLIS.2 | README READ fully; pushed 2026-07-10, 13,684 stars |
| S2.2 | TRELLIS.2 paper, "Native and Compact Structured Latents for 3D Generation" | https://arxiv.org/abs/2512.14692 | Abstract READ (published 2025-12-16) |
| S2.3 | microsoft/TRELLIS README (16 GB NVIDIA, CUDA 11.8/12.2, MIT; text-to-3D noted as less detailed) | https://github.com/microsoft/TRELLIS | README READ partly; pushed 2026-10-27, 14,557 stars |
| S2.4 | Tencent-Hunyuan/Hunyuan3D-2.1 README (shape 10 GB, texture 21 GB, both 29 GB; PBR paint; benchmark table) | https://github.com/Tencent-Hunyuan/Hunyuan3D-2.1 | README READ fully; pushed 2025-10-17, 4,735 stars |
| S2.5 | Hunyuan3D 2.1 community licence (territory excludes EU, UK, South Korea; outputs claimed by no one but use outside the territory is unlicensed; >1M MAU needs approval) | https://github.com/Tencent-Hunyuan/Hunyuan3D-2.1/blob/main/LICENSE | READ fully, 83 lines |
| S2.6 | Hugging Face card tencent/Hunyuan3D-2.1 (`license: tencent-hunyuan-community`, `extra_gated_eu_disallowed: true`) | https://huggingface.co/tencent/Hunyuan3D-2.1 | Card front matter READ |
| S2.7 | Hunyuan3D 2.0 paper | https://arxiv.org/abs/2501.12202 | Abstract READ (2025-01-21) |
| S2.8 | Hunyuan3D 2.1 paper | https://arxiv.org/abs/2506.15442 | Abstract READ (2025-06-18) |
| S2.9 | "Hunyuan3D 2.5: Towards High-Fidelity 3D Assets Generation with Ultimate Details" (LATTICE shape model up to 10B, PBR texture) | https://arxiv.org/abs/2506.16504 | Abstract READ (2025-06-19). No public weight repository found: GitHub returns 404 for `Tencent-Hunyuan/Hunyuan3D-2.5`, and a Hugging Face search for "Hunyuan3D-2.5" returned no model. Weights appear closed. |
| S2.10 | "Hunyuan3D-Omni: A Unified Framework for Controllable Generation of 3D Assets" (point cloud, voxel, box and pose conditioning) | https://arxiv.org/abs/2509.21245 | Abstract READ (2025-09-25); repo 676 stars, pushed 2025-10-17 |
| S2.11 | "Hunyuan3D Studio: End-to-End AI Pipeline for Game-Ready 3D Asset Generation" (part generation, polygon generation, semantic UVs) | https://arxiv.org/abs/2509.12815 | Abstract READ (2025-09-16). Describes a platform, not a released weight set. |
| S2.12 | "Hunyuan3D-Buffalo 1.0" (unified understanding, generation, editing; 87M-sample corpus) | https://arxiv.org/abs/2608.02711 | Abstract READ (2026-08-03). No released weights found. |
| S2.13 | wgsxm/PartCrafter README (part-level meshes from one image, MIT, NeurIPS 2025, tested on NVIDIA H20) | https://github.com/wgsxm/PartCrafter | README READ fully; 2,552 stars, pushed 2026-04-16 |
| S2.14 | PartCrafter paper | https://arxiv.org/abs/2506.05573 | Abstract READ (2025-06-05) |
| S2.15 | DreamTechAI/Direct3D-S2 README (1024³ sparse volumes, MIT, 10 GB at 512 and about 24 GB at 1024) | https://github.com/DreamTechAI/Direct3D-S2 | README READ partly; 1,316 stars, pushed 2025-09-26 |
| S2.16 | lizhihao6/Sparc3D README (1024³ sparse VAE) | https://github.com/lizhihao6/Sparc3D | README READ fully; 1,365 stars, pushed 2025-06-16; licence SPDX `NOASSERTION` |
| S2.17 | Sparc3D paper | https://arxiv.org/abs/2505.14521 | Abstract READ (2025-05-20) |
| S2.18 | buaacyw/MeshAnythingV2 README (artist-like meshes, hard limit of 1,600 faces, about 8 GB and 45 s on an A6000) | https://github.com/buaacyw/MeshAnythingV2 | README READ partly; 1,073 stars, pushed 2025-04-28 |
| S2.19 | "Meshtron: High-Fidelity, Artist-Like 3D Mesh Generation at Scale" (up to 64K faces, 1024-level coordinates) | https://arxiv.org/abs/2412.09548 | Abstract READ (2024-12-12). No public repository found (404). |
| S2.20 | "TriFlow: Generating Artist-Like 3D Mesh Topology via Nearest-Vertex Vector Fields" | https://arxiv.org/abs/2606.20131 | Abstract READ (2026-06-18). No code release verified. |
| S2.21 | "LATO.2: Factorized 3D Mesh Generation with Vertex and Topology Flow" | https://arxiv.org/abs/2607.10623 | Abstract READ (2026-07-12). No code release verified. |
| S2.22 | Stability-AI/stable-fast-3d and stable-point-aware-3d community licence (free under 1,000,000 USD annual revenue, registration required) | https://github.com/Stability-AI/stable-fast-3d | Licence READ fully. Repos: 1,999 stars pushed 2025-01-22, and 1,102 stars pushed 2025-05-05. |
| S2.23 | stepfun-ai/Step1X-3D README (Apache-2.0; geometry plus texture uses 27 GB and 152 s for 50 steps) | https://github.com/stepfun-ai/Step1X-3D | README READ partly; 910 stars, pushed 2025-09-08 |
| S2.24 | Step1X-3D paper | https://arxiv.org/abs/2505.07747 | Abstract READ (2025-05-12) |
| S2.25 | VAST-AI-Research/TripoSG README (MIT, CUDA GPU with at least 8 GB, shape only) | https://github.com/VAST-AI-Research/TripoSG | README READ partly; 2,008 stars, pushed 2025-04-18 |
| S2.26 | TripoSG paper | https://arxiv.org/abs/2502.06608 | Abstract READ (2025-02-10) |
| S2.27 | ahujasid/mcp-for-blender README (formerly blender-mcp; GPL-3.0; tools include `execute_blender_code`, `generate_3d` via Tripo/Hunyuan/Rodin/Meshy, Poly Haven and Sketchfab import) | https://github.com/ahujasid/mcp-for-blender | README READ partly; 38,917 stars, pushed 2026-12-14 |
| S2.28 | CadQuery/cadquery README (scripted CAD on Open CASCADE: fillets, lofts, STEP/STL) | https://github.com/CadQuery/cadquery | README READ partly; 6,292 stars, pushed 2026-12-13; licence SPDX `NOASSERTION` (Apache-2.0 is stated in its docs, not re-verified here) |
| S2.29 | build123d/build123d README (parametric BREP on Open CASCADE, Apache-2.0, Python 3.12–3.15) | https://github.com/build123d/build123d | README READ partly; 4,116 stars, pushed 2026-12-14 |
| S2.30 | Open-Cascade-SAS/OCCT (the kernel under both, LGPL-2.1) | https://github.com/Open-Cascade-SAS/OCCT | Metadata only; 3,288 stars, pushed 2026-12-13 |
| S2.31 | princeton-vl/infinigen README and BSD-3-Clause licence (procedural photoreal worlds, indoors, articulated assets) | https://github.com/princeton-vl/infinigen | README headings and licence head READ; 7,579 stars, pushed 2026-12-09 |
| S2.32 | zeux/meshoptimizer README (MIT; simplification, gltfpack, clustered LOD) | https://github.com/zeux/meshoptimizer | README READ partly; 9,497 stars, pushed 2026-12-13 |
| S2.33 | jpcy/xatlas README (MIT; unique UV generation, fork of thekla_atlas from The Witness) | https://github.com/jpcy/xatlas | README head READ; 2,655 stars, pushed 2024-06-16 |
| S2.34 | wjakob/instant-meshes licence (BSD-style, 2015) | https://github.com/wjakob/instant-meshes | Licence head READ; 6,346 stars, pushed 2022-01-03 |
| S2.35 | hjwdzh/QuadriFlow (quad remeshing; last push 2019-12-07; licence SPDX `NOASSERTION`) | https://github.com/hjwdzh/QuadriFlow | Metadata only; 906 stars |
| S2.36 | alicevision/Meshroom (node-based photogrammetry toolbox) | https://github.com/alicevision/Meshroom | Metadata only; 13,167 stars, pushed 2026-12-14 |
| S2.37 | TencentARC/InstantMesh | https://github.com/TencentARC/InstantMesh | Metadata only; 4,642 stars, pushed 2025-01-03, Apache-2.0 |
| S2.38 | VAST-AI-Research/TripoSR | https://github.com/VAST-AI-Research/TripoSR | Metadata only; 7,668 stars, pushed 2026-06-04, MIT |
| S2.39 | VAST-AI-Research/MIDI-3D (multi-object scenes, Apache-2.0) | https://github.com/VAST-AI-Research/MIDI-3D | Metadata only; 968 stars, pushed 2026-11-28 |
| S2.40 | MartinRapcan/blender-claude-skill (agent skill for headless Blender scripting: data-API rules, attachment-based assembly with an audit, three-scale detailing from a reference image, weathered materials, self-checking renders; MIT) | https://github.com/MartinRapcan/blender-claude-skill | README, `SKILL.md` and `references/detailing.md` READ; `geometry.md`, `assembly.md`, `gotchas.md`, `materials.md` skimmed. 4 stars, pushed 2026-11-13, commit ae55304. Cloned to `/data/modelling-tests/repos/blender-claude-skill` and its tests run here on 2026-12-14 (see FEASIBILITY.md). Added by the owner after the research pass |

## S3 — Papers on agent-driven modelling and evaluation

| ID | Paper | Status |
|---|---|---|
| S3.1 | "BlenderAlchemy: Editing 3D Graphics with Vision-Language Models" (a VLM edit generator paired with a VLM state evaluator, plus imagined reference images) | https://arxiv.org/abs/2404.17672 — abstract READ (2024-04-26) |
| S3.2 | "BlenderGym: Benchmarking Foundational Model Systems for Graphics Editing" (code-based reconstruction tasks; even the best VLM struggles with tasks easy for human Blender users; the verifier itself is a weak point) | https://arxiv.org/abs/2504.01786 — abstract READ (2025-04-02) |
| S3.3 | "3D-GPT: Procedural 3D Modeling with Large Language Models" | https://arxiv.org/abs/2310.12945 — abstract READ (2023-10-19) |
| S3.4 | "SceneCraft: An LLM Agent for Synthesizing 3D Scene as Blender Code" | https://arxiv.org/abs/2403.01248 — abstract READ (2024-03-02) |

## S4 — Established practice

| ID | Source | Status |
|---|---|---|
| S4.1 | Blender manual, Bevel operator: "The Bevel tool smooths out corners and edges. This helps make objects look more realistic — after all, nothing in real life is infinitely sharp." Documents Width, Segments, Profile Shape, Harden Normals, Miter and Intersection options. | https://docs.blender.org/manual/en/latest/modeling/meshes/editing/edge/bevel.html — READ the operator section (fetched 2026-12-14) |
| S4.2 | The earlier brief's treatment of the high-to-low, curvature/AO/cavity pipeline and the Substance-style layer order (height, macro, damage, wear, dirt, dust), with its own source list. This framework adopts those conclusions and does not re-derive them. | S1.5, sections 3 and 7 |
| S4.3 | Poly Haven asset licence page: all HDRIs, textures and models are CC0; commercial use, redistribution and resale permitted; attribution appreciated but not required. | https://polyhaven.com/license — READ the licence statement (2026-12-14) |
| S4.4 | ambientCG docs, licence page: all assets under CC0 1.0, including preview renders. | https://ambientcg.com/license — READ the licence statement (2026-12-14) |

## S5 — Not read, and why

| Item | Why |
|---|---|
| Adobe Substance 3D Designer node documentation | Returned 403 to the earlier brief (S1.5, section 10.1). Not re-attempted. |
| Polycount wiki (texel density, hard-edge shading) | Connection refused for the earlier brief. Not re-attempted. |
| Hunyuan3D 2.5, Studio and Buffalo weight repositories | No public repository exists (404s recorded under S2.9). |
| Rodin / Hyper3D, Meshy, Tripo (the commercial services) | Closed services with no readable technical documentation fetched this run. Mentioned only as integrations inside S2.27. |
| "Advances in Neural 3D Mesh Texturing: A Survey" (arXiv 2606.00137, 2026-05-28) | Listed by the arXiv query, not opened. |
| QuadriFlow licence text | The raw licence URL returned 404. |
| Every rendered image, `.glb`, `.png` and PDF page on this machine | Deliberately not opened: this run cannot accept image input. |
