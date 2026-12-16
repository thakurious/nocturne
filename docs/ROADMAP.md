# Roadmap: waves 4 to 8

Written 15 Dec 2026, after wave 3. The owner starts each wave explicitly. **Wave 4 was started on 15 Dec 2026**:
coordination in `docs/WAVE4.md`, task specifications in `docs/wave4/`. Waves 5 to 8 are plans only.
Since wave 4, delegated work runs only on DeepSeek V4.1 Flash 1214 (the owner's choice): every task gets a written
specification with numeric acceptance criteria, and visual review stays with the orchestrator.

## 1. Goals (from the owner)

1. **Kiln is the product**: a high-performance, optimised, scalable engine that AI agents can use to produce any
   kind of game. It must be documented well enough that an agent who did not write it can build on it.
2. **Kestrel Range is the first game and the proof**: as good as possible in graphics, physics, audio,
   navigation, terrain and environment, and gameplay. Its quality depends on the engine, so engine work comes first.
3. The Blueprint Bin guide library was the starting point, not a constraint. The fidelity bar is unchanged: high
   detail, grounded realism, nothing cartoonish or cardboard. Performance target: 60 FPS at 1920x1200 on the
   Arc 140V, with scalable presets.

## 2. Build or adopt: the rule

- **A library guide covers it well and the result is ours to shape** -> build our own from the guide.
- **No guide, a weak guide, or a commodity problem with a proven open-source answer** -> adopt the established
  solution (Rust crate, C/C++ library behind a thin wrapper, or an offline tool that produces files).
- Every adoption goes behind a Kiln interface, so it can be swapped, and is recorded in the table below with its
  licence. Languages: games and engine code are Rust.
- Before a wave adopts a library, a short spike checks that it builds here, fits wgpu 31 / the fixed 60 Hz
  simulation, and keeps headless verification working. None of the candidates below has been run yet except
  where stated.

| Area | Decision | Candidate | Licence | Notes |
|---|---|---|---|---|
| Navigation meshes | Adopt | `navmesh-rs` (pure-Rust port of Recast / Detour / DetourCrowd / TileCache) | check at spike | Young crate (about 2,600 downloads); fallback is the C++ `recastnavigation` (Zlib) behind a wrapper. Library guide `navmesh-navigation--recastnavigation` for integration |
| Trees, plants, rocks | Adopt, offline | `SamG-Coder/ProcThreeTree` (exports GLB with detail levels and wind data) | MIT | JavaScript, not embeddable; assets load through `kiln_asset`. Library guides for tree growth and impostors exist if we later need run-time variation |
| Sound content and checking | Adopt, offline | `Leonxlnx/earshot` (generates effects on CPU; can listen to and describe a sound file) | MIT | Python; needs a sound-file loader in `kiln_audio`. Also gives us a way to check sounds nobody has heard |
| Mesh simplification for imported models | Adopt | meshoptimizer | MIT | Already shown to work here in the modelling feasibility tests |
| Parallel jobs | Adopt | `rayon` | MIT / Apache-2.0 | Library job-system guides inform how work is split, not the pool itself |
| Tool and editor interface | Adopt | `egui` | MIT / Apache-2.0 | For editors and debug tools only; the in-game HUD stays ours |
| Network transport | Adopt | QUIC (`quinn`) or `renet` | check at spike | Netcode logic (prediction, rollback, replication) is built from the library's 20 guides |
| Model authoring | Adopt | Blender 5.3 + `blender-claude-skill`, forma, Poly Haven scans, TRELLIS.2 / PartCrafter on Colab | see `docs/modelling-framework` | Colab still needs the owner's answers (how it is driven, image source, credit budget) |
| Texture and sound file formats (JPEG, OGG) | Adopt | small decoder crates | check at spike | Only as needed by imported assets |
| Particle effects | **Decide in wave 4** | Own system vs `Effekseer` (C++ runtime with Vulkan and WebGPU renderers, plus an editor) | MIT | Ours was rebuilt in wave 3 and is acceptable but not finished. A spike compares one explosion in each |
| Rigid-body physics | **Decide in wave 6** | Own solver vs Rapier | Apache-2.0 | Ours is tested and deterministic. Re-evaluate when joints, vehicles and cloth arrive; a spike compares both on the same scenes |
| Entity storage | **Decide in wave 5** | Own (library guides) vs `hecs` / `bevy_ecs` | MIT / Apache-2.0 | Shapes the game-facing API, so it is decided with the extraction work |
| Neural cloth | **Spike in wave 6.2** | `zhojyu/nedo` (NVIDIA NeDO — ~113K params / ~225 KB FP16) | Apache-2.0 | Upstream repo uses PyTorch/CUDA, but the network itself is only ~113K params (tiny iterative graph optimizer). Spike exporting pretrained weights to a pure-Rust / WGSL compute pass paired with our XPBD collision safeguards so it runs natively on Arc 140V / all GPUs without Python or CUDA |
| Water, GI, reflections, terrain LOD, streaming, culling, fracture, cloth and joints, vehicles, weather, skeletal animation, game systems, netcode | Build from the guides | library guides listed per wave | ours | These are where the library is strongest |

## 3. Tracks that run in every wave

- **Engine as a product.** Documentation written for agents (how to build a game with Kiln, per-crate READMEs,
  a root instructions file), examples that are samples and not debug tools, and moving reusable code out of the
  game crates into the engine.
- **Verifiable without a screen.** Every feature keeps a headless check: captures, benchmarks, the headless
  simulation, offline sound rendering.
- **Performance budget.** Each wave ends with the same benchmark and a per-pass table; no wave may leave the
  High preset under 60 FPS at 1920x1200.
- **Machine courtesy.** Low priority, capped build jobs, one GPU job at a time (`docs/WAVE3.md` section 2).
- **Guide notes.** Still recorded per agent, now as a secondary result.

## 4. Wave 4: water, light, handling, models

| # | Work | Approach |
|---|---|---|
| 4.1 | Surface water and ocean: waves, shading, refraction, shoreline, caustics, water at night | Build from guides: ocean waves (2), water surface effects (3) |
| 4.2 | Simulated fluid that splashes and pours | Build from guides: particle and grid fluid simulation (2). Treated as an experiment on this GPU; kept only if it holds the frame budget |
| 4.3 | Bounce light, night, reflections (orchestrator's own work). Order: (a) triangle BVH on the CPU and light probes that record once what they see, re-lit every frame on the GPU from sun, shadows, lamps, sky and the previous bounce, with stored distances against light leaks; (b) night: physical moonlight, night-vision colour response, lamp spill through the probes, fix for explosion white-out; (c) screen-space reflections with probe and sky fallback; (d) lighting test suite (sealed-room leak test, 24-hour sweep, shadow sweeps, fixed review views) and a CPU reference path tracer on the same BVH | Build from guides: probe / surfel GI, stochastic screen-space reflections, reflection denoising, path tracing |
| 4.4 | Weapon handling: reload with the 32-part rifle's moving bolt and magazine, remaining feel issues, effects polish (smoke that reads as bubbles, many explosions at once) | Build; guides: springs and secondary motion, game feel, camera shake |
| 4.5 | Models pilot: one forma-plus-Blender test part, then the four plain weapons and one machine; scans for crates and barrels; desert rocks and dead trees from ProcThreeTree | Adopt (see table). Colab parts wait for the owner's answers |
| 4.6 | Sound content and verification with earshot; sound-file loading | Adopt, offline |
| 4.7 | Effects decision spike: one explosion in Effekseer against ours | Spike, then decide |
| 4.8 | Product: first engine guide for agents, root instructions file, per-crate READMEs | Write |

Done when: a body of water sits on the level and holds up at day and night; shaded faces and metal no longer
look flat; the reload shows parts moving; at least five assets have been replaced and judged in captures; the
benchmark still holds 60 FPS.

## 5. Wave 5: the large world (5 x 5 km) and the engine's shape

| # | Work | Approach |
|---|---|---|
| 5.1 | Tiled terrain with detail that follows the camera | Build from guides: terrain LOD, planet-scale terrain (for precision), terrain generation and erosion at scale |
| 5.2 | Streaming: background generation and loading with no frame hitches | Build from guides: asset streaming, city mesh streaming, portal preloading; adopt `rayon` |
| 5.3 | Seeing less: occlusion culling, impostors for distant objects, generated detail levels for imported meshes | Build from guides: visibility and occlusion culling, tree impostor capture, mesh LOD and virtual geometry; adopt meshoptimizer |
| 5.4 | Precision and scale: camera-relative coordinates; physics, navigation and sound that work per tile | Build |
| 5.5 | Navigation at scale: tiled navigation meshes and crowd movement replace the grid | Adopt `navmesh-rs` |
| 5.6 | First-pass content for 25 square kilometres: scattered rocks, plants, outposts along roads | Build from guide: procedural placement and scattering; assets from wave 4.5 |
| 5.7 | Extraction: move the player controller, weapon framework, effects, HUD and font, and sound direction out of the Kestrel crates into engine crates behind a game-facing API; decide entity storage | Build; decide own vs adopted |
| 5.9 | Agent interface (ideas taken from ForgeAX's workflow, not its code): one `kiln` command-line tool whose command tree is discoverable as JSON and whose every result is one JSON envelope (ok, value, files produced, error code with expected and hint); one acceptance command per project where "could not check" is a failure; a capture that also returns a luminance map and values at chosen pixels for agents without image input; playthrough scripts as data (step, wait for, read state, screenshot) | Build |
| 5.8 | Multiplayer groundwork: choose the model, audit determinism, define input and snapshot formats | Design from guides: lockstep, rollback, prediction, snapshot interpolation. No networking code yet |

Done when: the player can cross a 5 x 5 km map with no visible loading and no precision jitter at the same
frame rate; machines navigate anywhere on it; the game compiles against the extracted engine API.

## 6. Wave 6: shader & material craft, NeDO cloth & physics spikes, living world, and the first outside game

| # | Work | Approach |
|---|---|---|
| 6.0 | **Step 1 — absorb `gokayfem/shader-skills` & `gokayfem/glsl-studies` (both MIT):** build Nocturne's verified WGSL shader standard library (`shaders/lib/` + automated GPU shader math QA + `docs/SHADER_SKILL.md`); port procedural PBR material recipes (masonry, plaster, timber, wear/moss/rust, metals, textiles, snow/ice, gravel/cobbles) into `nocturne_procgen::texgen`; port realistic fire/smoke/rain/puddle VFX & half-res volumetric light shafts; adapt WebGPU terrain-ridge early-out & frame-budget optimizations from `shader-skills/worlds/` | Adopt & port (MIT, attribution in `THIRD_PARTY_NOTICES.md`) |
| 6.1 | **Step 2 — NeDO cloth spike + Own-vs-Rapier physics spike:** (a) spike porting NVIDIA NeDO (`zhojyu/nedo`, Apache-2.0, ~113K params) weights to pure-Rust / WGSL compute paired with XPBD/SDF collision safeguards, tested on capes, banners, flags & character cloth at 60+ FPS on Arc 140V — if fluid and fast, promote as Nocturne's primary cloth engine; (b) head-to-head spike of own `nocturne_physics` vs `rapier3d` on stacks, joints, fractured debris, vehicles & determinism | Spikes first, then build/adopt behind engine interfaces |
| 6.2 | Destruction: props, walls and machines that break properly | Build from guide (`mesh-fracture--dgreenheck-openfracture`); check pure-Rust 3D Voronoi cell clippers (`yuyttenhove/meshless_voro` / `mdt-re/voronoid`) if arbitrary imported GLBs hit geometry edge cases |
| 6.3 | Vehicles and their cameras | Build from guides (`vehicle-suspension--jrouwe-joltphysics`, `third-person-camera`, `virtual-camera-rigs`); cross-check Pacejka tire math against `antoniooodev/ten-tenths` |
| 6.4 | Vegetation and weather: grass, trees with impostors, tracks in sand/mud/snow, dust storms, rain, wet puddles, wind | Build from guides (`weather-effects`, `ground-deformation--brunosimon-folio-2025`) + `glsl-studies` (`liquids`, `ice`, `thermal`, `wear`) + `bevy_atmos` wetness/drying ideas |
| 6.5 | Settlements and interiors | Build from guides (`building-generation`, `town-generation`, `wave-function-collapse`, `dungeon-generation`); use `Henauxg/ghx_proc_gen` (MIT/Apache pure-Rust AC-4 3D WFC) if custom WFC stalls, and offline Blender Geometry Nodes skills for AAA modular architectural `.glb` kits |
| 6.6 | Sound in space: occlusion and propagation through the level | Study pure-Rust `JustGoscha/omg-audio` (portal propagation, knife-edge diffraction, wall transmission, HRTF) + `zaeem-creator/atrium-acoustics` vs wrapping Valve Steam Audio via `MaxenceMaire/audionimbus` behind a `nocturne_audio` trait |
| 6.7 | Player and machine physical presence: collisions, per-part damage | Build; guide: armour penetration |
| 6.8 | **Acceptance test:** a fresh agent, given only the documentation, builds a small driving or exploration game on Nocturne | Fix whatever it trips over |

Done when: the world reacts (breaks, bends, leaves tracks), has vehicles and weather, and a second small game
exists that its author built from the docs alone.

## 7. Wave 7: characters, game systems and tools (two halves)

| # | Work | Approach |
|---|---|---|
| 7a.1 | Skeletal animation: skins and clips in the importer, blending, compression | Build from guide: animation blending and compression |
| 7a.2 | Natural movement and crowds | Build from guides: motion matching, baked animation for crowds |
| 7a.3 | Human characters | Adopt: model pipeline from wave 4.5 (blocked until that is proven) |
| 7a.4 | Smarter characters: planners, language-model-driven characters, crowd movement | Build from guides: AI planners, LLM-driven NPCs; DetourCrowd through `navmesh-rs` |
| 7b.1 | Game systems as engine modules: inventory, dialogue, abilities and effects, wanted-level response | Build from guides |
| 7b.2 | Engine structure: scripting, hot reload, versioned saves, undo | Build from guides: scripting VM, hot reload, save and load, reversible state |
| 7b.3 | Tools: level editor, material graph, input rebinding, accessibility | Build from guides; adopt `egui` for the tool interface |
| 7b.4 | **Post-Wave-7 Three-Genre Engine Proof (owner milestone):** build 3 playable vertical-slice prototypes strictly on top of Nocturne's public API to stress-test every engine pillar: (1) **Project IGI-style tactical stealth FPS mission** (infiltrating a multi-building military compound: security cameras, alarms, patrol/investigate/combat AI, acoustic wall/door occlusion, suppressed/sniper/assault ballistics, binoculars/tactical map, enterable interiors, ladders/doors); (2) **6-DOF Space Battle** (starfighter & capital-ship skirmish: zero-gravity 6-DOF quaternion flight & inertial dampeners, `EnvironmentMode::Space` starfield/nebula/planet backdrop, turret/subsystem fracture, homing missiles, plasma/shield VFX, 3D lead-indicator HUD); (3) **Elden Ring-style action RPG slice** (open ruins/castle & dungeon interior, 3rd-person lock-on combat, skeletal animation + root-motion dodge i-frames/parry/stamina/poise, flowing cloth capes/banners, spells/inventory, grace checkpoints, dynamic weather & volumetric lighting) | Fix every engine gap or rough edge exposed by all 3 genres |

*(Prerequisite additions folded into Wave 7 to keep all 3 genres 100% engine-native: `EnvironmentMode::Space` zero-atmosphere sky/nebula + 6-DOF quaternion flight rig in `nocturne_gameplay`; 3rd-person lock-on camera, root-motion/combat hitboxes/i-frames & stamina/poise state in `nocturne_gameplay`/7b.1; security-camera/alarm/squad-alert sensors in `nocturne_ai` 7a.4.)*

## 8. Waves 8–10: studio & universal rigger, shipping scale, and multiplayer

- **Wave 8 — Creator & AI-Studio Workflow + Universal Any-Shape Rigger/Animator Side-Project:**
  - **Nocturne Studio** (§13): chat-on-the-left + live game-on-the-right + visual scene/level/material editor (`egui`) wired cleanly over the unified W5-11 JSON command bus, plus zero-restart hot reload, Look Recipes & deterministic GPU cutscene sequencer (`cpp-3d-styles` ideas), and adaptive music / procedural sound revival.
  - **Clean-room MIT Universal Any-Shape Rigger & Animator (companion Rust project, local on Core Ultra / Arc / NPU):**
    - *Strictly clean-room from published SIGGRAPH/Eurographics papers (zero AGPL code copied from FormFrame).*
    - **Skeleton extraction (`~0.1–0.3 s` CPU):** voxel 3D medial-axis thinning + Reeb graph / Laplacian contraction for *any* mesh topology (humanoids, quadrupeds, dragons, spiders, birds, mechs), optionally enhanced by a **tiny local neural joint/part predictor (`~15–25 MB` RigNet-style GNN / PointNet++ via ONNX Runtime `ort` + OpenVINO on Intel Arc 140V / NPU 4)** for ambiguous anatomy (robes, hands, complex creatures).
    - **Leak-free skinning (`~0.1–0.3 s` CPU):** pure-Rust **Geodesic Voxel Binding (SIGGRAPH 2013)** + heat diffusion + rigid-plate binding option for armor + GPU **Dual-Quaternion Skinning (DQS)** to prevent shoulder/elbow volume collapse.
    - **Smooth motion synthesis (`< 0.5 ms/frame`):** **PFNN / MANE / DeepPhase tiny MLPs (`~2–10 MB` ONNX)** for smooth biped & quadruped locomotion + **pure-Rust topology-aware FABRIK/IK gait & spring-chain engine** for arbitrary multi-legged/winged creatures + local **RTMPose/ViTPose-Small (`~15–40 MB` ONNX on Arc/NPU)** video-to-3D mocap retargeter, exporting standard glTF 2.0 `.glb` directly into Nocturne.
- **Wave 9 — GPU-Driven Scale & Multi-Platform Ship Readiness:**
  - Compute frustum + Hi-Z occlusion culling + `multi_draw_indirect` batching, automatic frame-graph aliasing, `.npak` asset cooking + BC7/ASTC texture compression, and verified Windows DX12 / macOS Metal / Linux Vulkan / handheld export (`nocturne build --bundle`).
- **Wave 10 — Multiplayer & Netcode (and On-Demand Genre Packs):**
  - Built on fixed-step determinism: transport (`quinn`/`renet`), authoritative server + client prediction, lag compensation, interest management for 5×5 km worlds, and optional rollback mode.
  - On-demand expansions only when a game needs them: 2D/2.5D toolkit, destructible voxels (`voxel-world`), flight physics, planet-scale terrain.

## 9. Open questions for the owner

1. Colab for models: how is it driven, where do input images come from, and what credit budget?
2. Multiplayer model: co-operative with one authoritative host, or competitive with rollback? (Needed by wave 5.8.)
3. Is the gun motion right after the 15 Dec fix (bob slowed to one cycle per two footsteps)?
4. Which small game should the fresh-agent test in wave 6 build: driving sandbox or exploration?

## 10. Big terrain and dense foliage: plan and tool survey (added 15 Dec 2026)

Survey result: no existing Rust / wgpu library gives terrain plus foliage that we can link. `bevy_terrain` needs
Bevy and is early (no shadows, collision or texturing); `terra` (Apache-2.0) is a planet-scale work in progress;
Terrain3D (MIT) is a Godot plugin. They are sources of ideas. What we adopt is asset tooling; the run-time is ours.

| Piece | Decision | Source |
|---|---|---|
| Terrain mesh for 5 x 5 km | Build: tiled heightfield, quadtree detail levels with morphing, far tiles baked to colour + normal | library guides (terrain LOD, erosion); ideas from `bevy_terrain` (chunked clipmap), Terrain3D (regions) |
| Placement | Build: density maps per plant community from slope, height, moisture and masks, dithered into points per tile when it streams in; nothing stored per instance | Horizon Zero Dawn GDC 2017 method; library guide procedural scatter |
| Grass | Build: blades generated on the GPU per tile (curved blades, clump variation, wind on control points), three density rings, fades into matching ground colour | Ghost of Tsushima GDC method; library guide grass rendering |
| Trees, shrubs, rocks | Adopt as assets: TreeGen Studio / ProcThreeTree (MIT; GLB with detail levels, wind data, impostor atlas; 683 trees, 181 shrubs, 93 grasses, 25 rocks). Runs in a browser only: needs a headless-browser export spike. Fallbacks: ez-tree (MIT), Blender scripted | README claims, not yet run here |
| Hero plants | Adopt as assets: Poly Haven plants category (57 models, very high polygon counts, need simplification) | pipeline from wave 4 task W6 |
| Detail levels, compression | Adopt: meshoptimizer (MIT), in `kiln_asset` since wave 4 | |
| Distant trees | Build: octahedral impostors baked by our renderer (colour, normal, depth), one quad each; shadow impostor idea from Terrain3D | library guide tree impostor capture |
| Drawing many instances | Build: culling and detail-level choice in a compute pass (frustum + depth pyramid), indirect draws, dithered cross-fades | |
| Streaming | Build: tiles in rings around the camera, generated and loaded on worker threads, budgeted uploads per frame | wave 5.2 |

Open: which plant communities the 5 km map has (the current level is dry desert), and the density an integrated
GPU can hold at 60 FPS. Measure early with one plant community before committing to content.

## 11. The 5 x 5 km map is the engine's test ground (owner's decision, 15 Dec 2026)

The owner: "The 5 KM map is my test ground for all kinds of terrains - forests, desert, mountains, rivers, oasis
etc. You can divide it in sections. Also a map where we can test movement, driving etc (both offroad and on
roads). Treat this as a test map to test whatever we want to implement in the engine."

So the map is not one biome and not a game level: it is a set of sections, each built to exercise engine features,
joined by roads. First layout (to be refined when wave 5 starts; every section at least 1 km^2 so streaming and
detail levels are exercised inside it):

| Section | Where | What it tests |
|---|---|---|
| Mountains | north-west | steep terrain, cliffs, long view distances, snow line, rock scatter, switchback road |
| Forest | north and centre, on the foothills | dense trees and undergrowth, impostors, occlusion, shade lighting, footpaths |
| River and lake | from the mountains south-east across the map to the coast | flowing water, banks, a ford, a bridge, wet materials |
| Coast | south edge | open sea, beach, shoreline foam |
| Desert with oasis | east | dunes, heat and dust, sparse scatter, palms and pond; the existing Kestrel Range compound sits here |
| Grassland | south-west | grass at full density, wind, long sight lines, a small settlement later |
| Proving ground | centre-south, flat, 1 x 0.5 km | a paved pad and airstrip for controlled tests: physics, vehicles, lighting, effects |
| Roads | everywhere | a paved loop of about 8 km with a 1.5 km straight, a mountain road, dirt tracks, and an off-road course (mud, rocks, steps, water crossing) |

Consequences: wave 5 terrain must support several ground-material sets and plant communities side by side with
blended borders; wave 6 vehicles get their test tracks from day one; each new engine feature names the section
where it is demonstrated.

## 12. VoxaGame (VoxaAILabs/VoxaGame) survey, 15 Dec 2026

Read, not run: README, LICENSE, notices, architecture document, and the source of the rigging folder and MCP
server (through a fetch agent). It is an Apache-2.0 desktop "AI game studio" in TypeScript (Electron) that
produces web games on Three.js / Phaser. Very new and small (3 stars, 762 commits; copyright lines name both
"VoxaGame Contributors" and "Fei Kang and PressMake Contributors").

| Part | What it really is | Use for Kiln |
|---|---|---|
| Image-to-3D, "T-pose auto-rigging and motion" in the README | A hosted paid service (Voxa3D, API key); model not named; not in the repo | Nothing to take. Using the service would be the owner's decision |
| `packages/core/src/humanoid-rig/` (about 6,600 lines) | A complete LOCAL auto-rigger, no neural network: isolates the body, finds 13 landmarks from voxel slices, builds a fixed 22-joint skeleton, computes skin weights by distance through the voxelised body (4 influences), retargets with two-bone IK, bakes a rigged GLB. Input must be one static humanoid in A- or T-pose; no fingers or face; tested on synthetic meshes only | **Port to Rust** as the rigging step of wave 7a (keep the Apache notice). Try it as-is first on real meshes |
| `cc0-motion-pack.ts` | Ten procedural clips (idle, walk, run, jump, guard, three attacks, hit, knock-out), CC0 | Take as the first animation set for humanoids |
| MCP server (16 tools) and architecture contract | Write-and-verify (edit in an isolated copy, build, automated playtest, then promote a revision), revision history / diff / rollback, simulate with idle vs active input across seeds | Ideas for wave 5.9 (agent interface): revisions with rollback, and promotion only after the acceptance gate |
| Three.js / Phaser runtime, Electron studio | Web stack | Not applicable |

Prerequisite on our side for any of the character parts: skins and animation clips in the loader, skinning in
the renderer (wave 7a.1).

## 13. Kiln Studio: chat on the left, the game being made on the right (owner's request, 15 Dec 2026)

Asked for after seeing VoxaGame's interface. Planned shape (not started):

- **Two processes.** `kiln_studio` is the window: a chat panel on the left, the game view on the right. The game
  runs as a child process that renders off screen and shares its frames with the studio (shared memory), with
  keyboard and mouse forwarded when the game view has focus. Reason: game code is Rust, so a change means a
  rebuild; the old game keeps running in the right pane until the new build is ready, then the studio swaps
  processes and restores state from a quick save.
- **Chat drives an agent CLI** in headless mode inside the project folder (the project's `AGENTS.md` and engine
  guide are its instructions); the panel shows the agent's messages, the files it changed and the checks it ran.
- **Promotion gate.** A change reaches the right pane only after build, tests and the project's headless
  acceptance checks pass; otherwise the failure is shown and the running game is untouched. Every promoted
  change is a revision with rollback (this needs version control in studio-managed projects).
- **Later:** data edits (levels, materials, tuning) applied without a restart; picking an object in the game view
  to talk about it; the level editor of wave 7b.3 lives in the same window.

First step is a spike: confirm the tool-interface library works with wgpu 31, show a shared-frame game view at
60 FPS, and round-trip one chat message through an agent CLI. Fits wave 5.9 (agent interface); the spike can run
earlier.

**Rigger trial result (15 Dec 2026, task W9, report `docs/wave4/reports/rigger.md`): usable with limits.**
Run unchanged on Blender Studio's CC0 human base meshes. Rigged 5 of 8 real meshes (realistic male and female,
a stylised male, the male at 5,000 and at 250,000 triangles) in 0.2 to 1.5 s each; skeleton placement passed
every check; walking poses look natural. Limits seen in the pictures and numbers: shoulders and armpits fold and
spike when the arms are raised (up to 9 to 23 cm in the attack pose); weight borders are blocky; separate
clothing layers are refused (`detached_large_island`), as is a narrow stance (`fused_legs`) and, correctly, a
statue. Not tested: T-pose input, manual pins, meshes from an AI generator. Decision for wave 7a: port it, and
add what it lacks (weight smoothing, a better shoulder, a path for clothing layers that copies weights from the
body), or compare first with a neural rigger on Colab if the owner approves Colab use.

## 14. Before wave 5: engine design review (owner's instruction, 15 Dec 2026)

Wave 5 does not start until the owner and the orchestrator have gone through these together:

1. **Organisation.** The owner's view: the engine code "is scattered" and "has no name". Propose a proper
   layout: which crates are the engine, which are the game, which are tools; what moves out of the `kestrel_*`
   crates (the 15 gaps listed in `docs/ENGINE_GUIDE.md`); a public interface a game links against; where assets,
   tools, samples and documents live; version control for the workspace (it has none today).
2. **Name.** "Kiln" and "Kestrel Range" were the orchestrator's working names, never chosen by the owner. Bring
   options and let the owner decide; renaming crates is cheap now and expensive later.
3. **Capabilities when fully built.** One page: what the engine will do at the end of the roadmap, and what it
   deliberately will not.
4. **Specialities.** What it should be better at than the alternatives (candidates: built for AI agents to
   drive and verify without a screen; deterministic simulation; one consistent physical lighting model;
   offline asset pipeline from open tools).
5. **Optimisation with high-quality graphics.** How it targets the best performance while keeping fidelity: the
   frame budget per pass on the reference GPU, scalable presets, GPU-driven drawing, streaming, what is measured
   automatically each wave, and what the quality bar is per preset.

Inputs to bring: measured frame budget after wave 4, the gaps list, the findings from ForgeAX and VoxaGame
(sections 9 to 13), and the open questions in section 9.
