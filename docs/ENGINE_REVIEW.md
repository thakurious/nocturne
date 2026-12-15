# Engine design review: proposal (15 Dec 2026)

Prepared before wave 5, as the owner asked (`docs/ROADMAP.md` section 14). Nothing in it is decided until the
owner says so. "Kiln" and "Kestrel" are used below only because they are the names in the code today; section 3
proposes names. `R` = the workspace root.

## Owner's answers (15 Dec 2026, third session)

| # | Answer | Consequence |
|---|---|---|
| D3 | Engine name: **Nocturne** (not in the shortlist; the name check in section 3 has NOT been done for it yet) | Crate prefix and command would become `nocturne`; the rename is part of the wave-5 reorganisation and waits for the name check (crates.io, trademarks, games, other engines) |
| D4 | Game name: **keep Kestrel Range**. The game is only a demo that shows what the engine can do | The game is a showcase, not a product: it gets no features that the engine does not need |
| D7 | **Yes**: High renders at about 80 % and upscales, with a measured picture-quality limit; Ultra stays native | Per section 6.5 |
| D5 | **3D only for now** | As proposed |
| D8 | **Linux, Windows and macOS** (changed from Linux and Windows) | wgpu gives Vulkan / DX12 / Metal, but the renderer must be checked against what Metal offers: no indirect-count multi-draw, no ray query, and BC compression and timestamp queries need checking. Every GPU feature goes behind a capability check with a fallback. I cannot test macOS on this laptop: needs a Mac or a CI runner (the owner's decision) |
| D10 | **Colab is wanted**. The tools were copied to `/data/shared-tools/colab` for everyone to use | Done, see below. Colab is no longer "not now" |
| D13 | Effects: compare the effect quality the engine targets against the effects our own builders (agents) have created. Interpretation to confirm: run the Effekseer-class reference comparison I had suggested skipping | A measured effect comparison becomes a wave-5 or wave-6 task, with a written specification |

**Fourth message, same day: "all the decisions you can take, the default ones which you suggested ... just focus on wave 5."**
Every decision that is still open is therefore taken as my recommendation in this document, with these changes by the owner:

| # | Decided | Note |
|---|---|---|
| D1 | Yes: engine / games / tools layout, one facade crate, the 15 gaps move into the engine | Opens wave 5 (`docs/WAVE5.md`) |
| D2 | Yes: local git, large assets through git-lfs, `captures/` and `target/` outside version control; remote copy = bare repository on `/data` (no account) | GitHub later, if the owner asks |
| D6 | Specialities: **agent-drivable, realistic, very well optimised**. Added by the owner: the engine must be able to make **any kind of 3D game** (RPG, open world, first-person shooter, driving, and so on) with high-detail environments, textures and world building | Capability list in section 4 is the target; 2D is later |
| D9 | Sound: **no work now**. The owner will design a new synthesis system later | Wave 5 touches sound only where the reorganisation moves code; the Freesound and recordings question is closed for now |
| D10 | Colab: tools are shared (above); nothing in wave 5 depends on it | |
| D11 | Multiplayer and co-operative play: **later**. Wave 5.8 (groundwork) is not started in this wave | Determinism audit stays a habit, not a task |
| D12 | Gun feel: not decided; waits until the owner has played it | Not a wave-5 blocker |
| D14 | Acceptance-test game: **driving** (default) | Wave 6, unchanged |
| D3 | Name check done: no 3D engine called Nocturne exists. Against it: a 1999 horror game by Terminal Reality of that name and an unrelated, almost unused crate `nocturne` (0.0.1, "Code analyzer", 43 downloads). Prefixed crate names (`nocturne_core`, ...) are free on crates.io. | Accepted: crates are prefixed `nocturne_`, the command is `nocturne` |

Still the owner's to decide later: a Mac (or a cloud Mac runner) for testing; GitHub hosting; recorded sound.

**Hard architectural rule added by the owner (15 Dec 2026):** everything built going forward MUST be split into two distinct parts — (1) a generic, data-driven **engine capability** (`engine/crates/*`) reusable for any future game or world condition, documented so future agents use it automatically; and (2) a **game/demo layer** (`games/kestrel/*`, test maps) built strictly *from* those engine capabilities. Kestrel Range must never be fused into engine crates.

**Shared Colab tools** (`/data/shared-tools/colab`): copied unchanged from `/data/stealth-game/tools/colab`
(`colab_api.py`, the notebooks, `TOOLSET_GUIDE.md`, the self-test, `reference/colab-building-pipeline.md`), plus a small
launcher `colab` that keeps its output folders (`runs/`, `vault/`) inside the shared folder instead of
`/data/gamedev`. The copy's self-test passes (127 of 127 checks, offline, against a mock). **Not copied on purpose:** the
Google sign-in (`~/.config/stealth-colab/client_secret.json`, `config.json`, `token.json`). They belong to one Google
account; each person signs in once with `colab auth`. Nothing was run against the real Colab service.

## 0. Decisions asked of the owner (summary)

| # | Decision | My recommendation | Section |
|---|---|---|---|
| D1 | Layout: engine / games / tools folders, one facade crate a game links against, 15 gaps moved into the engine | Yes, as section 2, done as the first block of wave 5 before any new feature | 2 |
| D2 | Version control | Local git now (no account needed), large assets through git-lfs (installed), captures stay outside; a remote host only if you want one | 2.7 |
| D3 | Engine name | **Sextant** (alternatives: Assay, keep Kiln) | 3 |
| D4 | Game name | **Dry Run** or keep **Kestrel Range** | 3 |
| D5 | Scope: 3D only, or 2D games too | 3D first; 2D through the same renderer later, no dedicated 2D toolkit | 4 |
| D6 | The three things it is best at | Agent-drivable and checkable without a screen; measured realism; high fidelity on integrated and handheld GPUs (determinism supports all three) | 5 |
| D7 | Is a temporally upscaled image acceptable for the High preset? | Yes: High renders at about 80 % and upscales, with a measured picture-quality limit; Ultra stays native | 6.5 |
| D8 | Platforms | **Decided by the owner: Linux, Windows and macOS** (Vulkan, DX12 and Metal through wgpu) | 4 |
| D9 to D14 | The six open questions from `docs/HANDOFF.md` section 6 | see section 7 | 7 |

## 1. Where we stand

- **Code:** 9 engine crates (about 60,000 lines of Rust plus 5,500 of shaders), 2 engine tool crates (lab, samples),
  6 game crates (22,300 lines). Build, 275 tests, the headless game run and the documentation checker all pass.
- **Assets** 182 MB, **review pictures** 1.8 GB, **no version control**, backups are tar files.
- **Frame time** (full game, 1920x1200 High, dynamic resolution off): 17.9 ms per frame, of which GPU 15.5 ms.
  Largest passes: forward 5.9, TAA 1.6, shadows 1.4, AO 1.3, prepass 1.0, water 1.0, post 0.9, clouds 0.75,
  sky and fog 0.7 ms.
- **New finding while preparing this review: the benchmark adds CPU and GPU time together.**
  `kestrel/src/modes/bench.rs` calls `renderer.wait_idle()` after every frame, so its frame time is
  sim + CPU submission + GPU, one after the other. The real game (`kestrel/src/app.rs`) keeps up to two frames in
  flight, so the CPU prepares frame N+1 while the GPU draws frame N, and its frame time is close to the larger of
  the two, not their sum. With GPU 15.5 ms and CPU about 2 ms, the game should be near 64 FPS at native resolution,
  not 56. **Not yet measured**: the integrated GPU also lowers its clock when it idles between serialised frames,
  which can bend both numbers. First step after the review: a pipelined bench mode that reports frame pacing the
  way the game runs, next to the per-pass GPU table. The "60 FPS missed" conclusion of wave 4 may be wrong.

What is wrong with the shape today (the owner's "scattered, no name"):

1. **Engine features live in the game.** The game loop, window, input, cameras, springs, scene and asset
   bookkeeping, HUD and font, effects, sound director, character movement, save format, capture / bench / selftest
   modes: all in `kestrel*` crates (`docs/ENGINE_GUIDE.md`, Gaps 1 to 15). A second game would copy them.
2. **Engine crates hold game content.** `kiln_procgen` mixes generic tools (noise, terrain, scatter, mesh kit,
   texture kit) with this game's level layout (`level/world.rs`), 31 material recipes and themed mesh kits.
3. **Two copies of everything shell-like.** `kiln_lab` repeats the window, input, camera and bench code of the game,
   and the bounce-light scene hand-over exists in both.
4. **The renderer is one 17,000-line crate whose central files every feature edits** (`lib.rs`, `settings.rs`,
   `renderer.rs`). That is why wave 4 needed "add lines only, tag them" rules for shared files.
5. **The same scene is described three times** (level description, renderer instances, bounce-light source).
6. **Documents are spread** over `ARCHITECTURE.md` (a wave-1 contract, partly out of date), `ENGINE_GUIDE.md`,
   the roadmap and per-wave sheets.
7. **No version control**, so every agent rule is built around "never delete, never reset".

## 2. Organisation

### 2.1 Principles

- **Three kinds of code, three folders:** `engine/` (reusable, no game names in it), `games/` (one folder per game,
  each with its own crates, assets and documents), `tools/` (programs that make or check things; never linked by a
  game).
- **A game links one crate**: the engine's facade crate (`sextant` if that name is chosen). Its `Cargo.toml` lists
  nothing else of ours and never `wgpu` or `winit` directly. The second game (the acceptance test of wave 6) is built
  in a separate folder outside the workspace to prove this.
- **Dependencies point one way:** core <- systems (physics, audio, ai, asset, procgen, trace, fluid) <- render <-
  gameplay kit and ui <- app <- facade <- games. No engine crate depends on a game crate (true today, kept).
- **Features plug in, they do not edit the centre.** A renderer feature (water, clouds, GI) owns its settings
  section, its passes and its shaders, and registers them; it does not add lines to `renderer.rs`.
- **Every game gets the agent tools for free.** Capture, bench, headless run, selftest and scripted playthroughs
  move into the engine's app crate, so any game built on it answers the same commands.

### 2.2 Proposed layout

```
R/
  Cargo.toml                one workspace for engine, games and tools (shared target/, one lock file)
  AGENTS.md, README.md      entry points for agents and people
  engine/
    crates/                 the engine (table 2.3)
    samples/                small runnable programs behind the guide (today kiln_samples)
    docs/                   GUIDE.md, conventions, per-crate references, performance budget, decisions/
  games/
    <game>/                 crates: game (binary), sim, machines, present, sound, content, proto
      assets/               this game's own files (rifle, sight, pistol)
      docs/                 game design, the game's contract (today's ARCHITECTURE.md, rewritten)
    testbed/                the 5 x 5 km test map as its own program (wave 5): sections, free camera,
                            driving, every feature demonstrated where ROADMAP section 11 says
  assets/                   the shared library: props/, plants/, later rocks, materials, sounds;
                            one manifest per folder (source, licence, checksum, how it was produced)
  tools/
    cli/                    the `<engine>` command (ROADMAP 5.9): one JSON envelope per result
    lab/                    render lab (today kiln_lab, shrinks as testbed grows)
    studio/                 later: chat on the left, game on the right (ROADMAP section 13)
    pipeline/               fetch_polyhaven.py, treegen_export.mjs, rigger trial, check_docs.py
  docs/                     project level: ROADMAP, HANDOFF, waves/ (WAVE2..4 and their task sheets), reviews/
  captures/                 review pictures, not in version control (kept on /data, linked)
```

### 2.3 Engine crates

Names below use a neutral prefix `e_`; it becomes the chosen engine name.

| Crate | Holds | Comes from |
|---|---|---|
| `e_core` | maths and geometry, fixed step and time, seeded random numbers, profiler, ids, versioned save helpers, job pool (`rayon`) | `kiln_core`; save helpers from `kestrel_sim/save.rs` (Gap 3) |
| `e_platform` | window, surface and swap chain, resize and focus, keyboard / mouse / gamepad, input actions and rebinding, paths | `kestrel/app.rs`, `input.rs`, `kiln_lab` copies (Gaps 10, 14) |
| `e_app` | the `Game` trait and the loop: fixed-step simulation, interpolation, frame pacing; run modes (window, headless, capture, bench, selftest, scripted playthrough) | `kestrel/game.rs`, `interp.rs`, `modes/`, `script.rs` (Gap 1) |
| `e_world` | entity storage, transforms, the one scene description that render, physics, navigation and bounce light all read; streaming cells later | `kestrel/scene.rs`, `kestrel_sim/core.rs`, `host.rs` (Gaps 2, 11); fixes "described three times" |
| `e_asset` | model and image loading, detail levels, asset database and path resolution, background loading, texture compression and its cache | `kiln_asset`; `kestrel/assets.rs`; `bcn.rs` moves here from the renderer (Gap 15) |
| `e_render` | device, resources, culling, materials, passes; features as modules: `sky/`, `water/`, `gi/`, `post/`, `particles/` | `kiln_render`, reorganised inside |
| `e_trace` | CPU ray tracing, light probes, later the reference path tracer | `kiln_trace` |
| `e_physics` | rigid bodies, queries, character body; joints and vehicles in wave 6 | `kiln_physics` (Gap 4 later) |
| `e_audio` | mixer, synthesis, sound files, reverb; the event-to-sound director | `kiln_audio`; generic part of `kestrel_sound` (Gap 7) |
| `e_ai` | navigation, behaviour trees, perception, steering; a reusable agent piece (health, senses, behaviour) | `kiln_ai`; generic part of `kestrel_enemies` (Gap 8) |
| `e_procgen` | noise, terrain, erosion, scatter, mesh kit and texture kit as tools, no game content | `kiln_procgen` minus `level/`, `texgen/recipes.rs`, `meshkit/kit/` (Gap 12) |
| `e_fluid` | liquid simulation | `kiln_fluid` |
| `e_ui` | immediate-mode drawing, SDF font, layout, menus | `kestrel_present/draw.rs`, `font.rs`, `text.rs`, `menu.rs` (Gap 6) |
| `e_gameplay` | cameras (first person, spring arm, fly, later vehicle and top-down), damped springs, first-person movement, weapon and viewmodel framework, effects director (events to particles, decals, lights) | `kestrel/camera_fx.rs`, `freecam.rs`, `spring.rs`, `probe.rs`, parts of `viewmodel.rs`; `kestrel_sim/player.rs`, `weapons.rs`; `kestrel_present/fx.rs` (Gaps 5, 13) |
| `e_anim` | skins, clips, blending, rigging (wave 7a) | new (Gap 9) |
| `sextant` (facade) | re-exports the above behind features, a `prelude`, the stable surface | new |

What stays in the game: the rules (weapons' numbers, the Gauntlet and Fabricator, machines' behaviour, menus' rows,
HUD layout), the level layout and its materials and mesh kits (a new `content` crate), the bot, its sounds' mapping.
`kestrel_proto` stays as the game's sim-to-presentation contract; its pattern (the simulation produces a snapshot
and events, presentation and sound only read them) becomes the engine's recommended shape, because it is what makes
headless runs, replays and later networking possible.

### 2.4 Public interface (sketch, to be designed properly in the first wave-5 task)

```rust
use sextant::prelude::*;

struct MyGame { /* simulation state */ }

impl Game for MyGame {
    type Snapshot = MySnapshot;            // what presentation may read
    fn setup(ctx: &mut SetupCtx) -> Self;  // load assets, build the world
    fn tick(&mut self, input: &Input, world: &mut World) -> Self::Snapshot;   // fixed 60 Hz, deterministic
    fn present(&mut self, snap: &Self::Snapshot, frame: &mut Frame);         // cameras, instances, UI, sounds
    fn checks(&self) -> Vec<Check> { vec![] }                                // the project's acceptance checks
}

fn main() { sextant::run::<MyGame>(); }   // window, or --headless, --capture, --bench, --selftest, --script
```

Stability tiers marked in the documentation: stable (only additive changes), experimental (may change each wave).

### 2.5 Entity storage

Already scheduled for wave 5 (own versus `hecs` / `bevy_ecs`). Proposal: decide it with a two-day spike inside the
reorganisation, judged on three numbers: lines a new game writes for the mini-game sample, tick time for 10,000
entities, and whether saved state stays deterministic. My leaning: a small own store (typed arenas with generational
ids) because the engine's speciality is determinism and readable state for agents, and our games have thousands,
not millions, of entities.

### 2.6 Documents

- `engine/docs/GUIDE.md` (today's `ENGINE_GUIDE.md`, refreshed for wave 4 and checked by `check_docs.py`).
- `engine/docs/conventions.md` (units, axes, depth, light units, determinism rules: today scattered over
  `ARCHITECTURE.md` and `WAVE4.md` section 3).
- `engine/docs/performance.md` (the budget in section 6, updated by the bench each wave).
- `engine/docs/decisions/NNN-title.md`: one short file per build-or-adopt or design decision, so an agent can see
  why something is the way it is.
- `games/<game>/docs/`: the game's design and contract.
- `docs/`: roadmap, handoff, the per-wave sheets moved into `docs/waves/`.

### 2.7 Version control

- `git init` at `R`, one first commit of today's state after a tar backup. No account or service needed.
- `.gitignore`: `target/`, `captures/`, scratch. Assets (182 MB, binary) through **git-lfs** (version 3.8.1 is
  installed); the derived texture cache is not committed.
- How it changes the work: each delegated task runs in its own git worktree and branch, I review and merge. The
  "files outside your row are read-only" and "add lines only, tag them" rules can then relax to normal review,
  and a bad change is one `git revert`. Agents still never push, reset or rewrite history.
- A remote (GitHub private repository, or a bare repository on `/data` as an off-laptop-disk copy) is your
  choice; I recommend the bare repository on `/data` now (no account) and decide hosting later.

### 2.8 Order of the move (each step builds and passes the tests before the next)

1. Backup, `git init`, first commit. Pipelined bench mode, baseline numbers.
2. Rename (if a new name is chosen): crates, paths, environment variables (`KILN_*`, `KESTREL_ASSETS`), documents,
   launcher script and desktop entry. One scripted, mechanical step.
3. Folders: `crates/` into `engine/crates/`, `games/<game>/crates/`, `tools/`. Mechanical.
4. `e_platform` and `e_app` out of the game and the lab (both then use them).
5. Game content out of `e_procgen` into the game's `content` crate.
6. `e_ui`, `e_gameplay` (cameras, springs, movement, effects director), audio director, save helpers.
7. `e_world` with the entity storage decision; the one scene description.
8. Facade crate; the game's `Cargo.toml` reduced to the facade and its own crates.
9. The `<engine>` command-line tool on top of the app modes (ROADMAP 5.9).

Steps 3 to 6 suit delegation with written specifications; 1, 2, 7 and 8 are design-heavy and I would do them or
specify them in detail. Estimated: steps 1 to 6 one wave-sized block; 7 to 9 the next.

## 3. Names

Criteria: short (crate prefix and command typed thousands of times), says something true about the engine, not the
name of a known engine, game or graphics library, easy to say. Checks below are quick web searches only; a fuller
check (crates.io, trademarks) follows for the shortlist.

### Engine

| Name | Why it fits | Against |
|---|---|---|
| **Sextant** (recommended) | An instrument that finds where you are by measuring the sun and stars: measurement, physical light, open worlds, navigation | 7 letters; a small itch.io engine for Ultima remakes uses the name |
| **Assay** | The test that proves what a material is made of: everything checked by measurement, the engine's core habit | Sounds clinical; "assay check" reads oddly; an AI agent registry uses the word |
| **Kiln** (keep) | Raw material fired into finished goods; already everywhere in the code, zero cost | Double Fine shipped a game called Kiln in 2025; `kiln_core` is taken on crates.io by an unrelated build tool |
| **Plumb** | True, measured, short | Several AI developer tools are called Plumb |
| **Gnomon** | The part of a sundial that casts the shadow: sun, shadow, measurement | Gnomon is a well-known computer-graphics school |

Ruled out on conflicts: Keel (an agent-oriented Rust engine already exists under that name), Forge, Anvil, Lumen,
Bedrock, Foundry, Basalt, Cinder, Vellum, Crucible.

### Game

The first game is a first-person sandbox on a desert test range against machines, later placed in the 5 km test map.

| Name | Why | Against |
|---|---|---|
| **Kestrel Range** (keep) | Already in the code, launcher and pictures | "Kestrel" is crowded: Remedy's cancelled Kestrel, the Elite Dangerous Kestrel ship, a mobile sniper game |
| **Dry Run** (recommended) | A trial before the real thing (it is the engine's first proof), and dry country | A common phrase, harder to search; also a mission name inside Icarus |
| **Saltpan** | A real desert landform, distinctive, no game found with the name | Says nothing about the game's action |
| **Karoo Range** | The scanned rocks are from the Karoo; a real semi-desert, grounded | A real place name |
| **Live Fire** | A range term, says what happens there | Generic |

If the engine name changes, the command becomes that name (`sextant capture ...`) and the crates take its prefix.

## 4. Capabilities when fully built (end of wave 8)

**A game made with it can have:**

| Area | Capability |
|---|---|
| World | Streamed open worlds of at least 5 x 5 km, camera-relative precision, several biomes side by side (desert, forest, mountains, rivers, coast, grassland), roads and off-road ground; interiors and settlements |
| Rendering | One physical lighting model in real units: measured sky and atmosphere, clouds, sun and moon, probe bounce light, reflections on water, metal and wet ground, ocean, rivers and lakes, GPU grass and impostor trees, weather (rain, dust, wind), night with lamps; scalable presets from handheld to desktop; dynamic resolution and temporal upscaling |
| Physics | Rigid bodies, characters, joints, ropes and cables, vehicles with suspension, destruction, cloth and soft bodies; deterministic at 60 Hz |
| Characters | Skinned characters with blending and motion matching, automatic rigging of humanoid meshes, IK |
| AI | Navigation meshes over the whole world, crowds, behaviour trees, utility and planners, perception, language-model-driven characters as an option |
| Audio | Synthesised and recorded sound, spatial sound with occlusion and propagation, music system |
| Game systems | Input with rebinding and gamepads, cameras for first person, third person, vehicles and top-down, UI and HUD, inventory, dialogue, abilities, saves with versions, replays |
| Multiplayer | The model chosen in D11, built on deterministic simulation and snapshots |
| Agent tools | One command with discoverable JSON commands, captures with numeric read-outs, acceptance checks per project, scripted playthroughs, benchmarks with per-pass tables, a studio with chat and live game view |
| Content pipeline | Open, offline, scripted: scans (Poly Haven), generated plants (TreeGen), Blender, mesh simplification, texture compression, sound checking (earshot); every asset with source and licence recorded |

**What it will deliberately not do** (unless you ask later):

- Consoles, phones, the web browser, VR.
- A visual editor that competes with Unity or Unreal; tools stay small (egui) and the command line comes first.
- Visual scripting or a scripting language for game logic in the first version (games are Rust; a scripting VM is
  on the roadmap in wave 7b only for hot reload).
- Film-grade humans (MetaHuman level), strand hair, Nanite-style virtual geometry, planets and voxel worlds
  (only on request; ROADMAP wave 8).
- Massive online games; large-scale server infrastructure.
- A dedicated 2D toolkit (sprites, tile maps); 2D games can use the renderer with an orthographic camera (D5).

## 5. Specialities: what it should be better at than the alternatives

The honest context first: "built for AI agents" is no longer unique. Summer Engine (an agent-driven engine with an
MCP server), ForgeAX (TypeScript, WebGPU, command-line first, JSON results) and Keel (Rust, agent tools for
screenshots and replays, proprietary) already claim it (web search, not verified by running them). So the
speciality has to be the combination that none of them has:

1. **Driven and checked without a screen, by an agent that may not see images.** Every result is a number or a
   file: captures that also return luminance maps and values at chosen pixels, benchmarks with per-pass tables,
   headless simulation, offline sound rendering with analysis, a documentation checker. "Could not check" is a
   failure. We already work this way every wave with a model that cannot view pictures; that is the proof.
2. **Measured realism.** One lighting model in real units, compared with measured sky data and with a reference
   path tracer on the same scene (wave 4.3d, to finish). A picture is accepted by numbers (sky light in kilolux,
   leak tests, reference comparisons), not by taste. No other engine in this space ships its own ground truth.
3. **High fidelity on integrated and handheld GPUs.** Built and budgeted on an Intel Arc 140V, the class of chip in
   thin laptops and handhelds (Lunar Lake, Steam Deck class, Ryzen Z-series). Most engines are tuned on desktop
   cards and scale down; this one is tuned on the small chip and scales up.

Supporting all three: **deterministic simulation** (same seed, same result on any thread count; tested), which
gives replays, regression tests by hash, and the base for networking; and an **open offline asset pipeline**, so a
game needs no paid service or account.

## 6. Best performance with high-quality graphics

### 6.1 Rules

1. **Measure the way the game runs.** Pipelined bench (frames in flight) for frame rate and pacing; serialised
   bench only for per-pass GPU times; alternating A/B for any per-feature claim (separate runs drift up to 1 ms).
2. **Budget GPU time per pass, and hold it.** Every wave ends with the same benchmark and the table below.
3. **Quality is measured too.** Every optimisation is accepted only with a picture comparison against a reference
   on the fixed review views (proposal: adopt the FLIP image metric, BSD-3, as an offline tool), so speed is never
   bought with a quality loss nobody noticed.
4. **The integrated GPU is limited by memory bandwidth first** (it shares LPDDR5X with the CPU): fewer full-screen
   passes, smaller formats, half-precision maths, compressed textures, and work spread over frames.

### 6.2 Proposed budget, High preset, 1920x1200 output (GPU ms)

Frame target: GPU 14.5 ms on average and 16.0 at the 95th percentile, leaving room for the desktop compositor, which
shares this GPU.

| Pass | Now (native) | Budget | How |
|---|---|---|---|
| Shadows | 1.4 | 1.1 | cache the far cascades and re-render them every few frames or when the sun moves; GPU culling of casters |
| Prepass | 1.0 | 0.8 | fewer draws (GPU-driven), cheaper vertex format |
| Ambient occlusion | 1.3 | 0.6 | half resolution with depth-aware upsampling |
| Forward | 5.9 | 4.5 | half precision in lighting, material detail by distance, render scale (6.5) |
| Water (when in view) | 1.0 | 0.8 | reflection march at half resolution |
| Sky, clouds, fog | 1.45 | 1.0 | clouds at quarter resolution with reprojection; sky map shared by everything that reads the sky |
| Transparent and particles | 0.25 | 0.5 | room for the effects polish |
| TAA and upscale | 1.6 | 0.9 | one combined temporal pass that also upscales |
| Bloom, exposure, post | 1.5 | 0.8 | merge into fewer passes; compute |
| Bounce light | 0.17 | 0.2 | |
| UI | 0.03 | 0.1 | |
| **Room for waves 5 to 7** (terrain, grass and trees, reflections on metal, skinning, weather) | | **3.2** | |
| **Total** | **15.5** | **14.5** | |

Notes: the forward pass was found pixel-bound in wave 2 (about 3.1 ms of geometry and lighting, 2.8 ms of material
reads); texture compression and filtering settings did not change its time, so they are not retried.

### 6.3 Levers, largest first

1. **Temporal upscaling as the normal High path** (D7): render about 80 % of the pixels (1536x960) and reconstruct
   1920x1200. Pixel-bound passes (forward, AO, water, clouds, most post) shrink by roughly a third: about 4 ms. Build
   our own from the TAA we have, or port AMD FSR 2 (MIT, open source shaders) to WGSL. Intel XeSS is not usable
   through wgpu.
2. **Merge and shrink the full-screen chain**: TAA plus upscale in one pass, bloom and exposure and tone mapping in
   fewer passes, 11-11-10 float targets where alpha is unused (half the bytes of `Rgba16Float`).
3. **Half-precision shader maths** (`shaderFloat16` is supported on this GPU; wgpu exposes it as `SHADER_F16`):
   lighting and post in f16 where the range allows.
4. **Spread work over frames**: shadow cascades, clouds, probe re-light, sky map update each at their own rate.
5. **GPU-driven drawing** for the 5 km world: culling and detail-level choice in a compute pass (frustum, then depth
   pyramid for occlusion), indirect multi-draw (`multiDrawIndirect` and `drawIndirectCount` are supported here), so
   draw cost stays flat as the world grows. Not a big gain today (CPU submission is about 2 ms), essential for wave 5.
6. **Streaming with budgets**: tiles generated and loaded on worker threads, a fixed upload budget per frame,
   frame-time 99th percentile as the hitch measure.
7. **Hardware ray queries, as a spike only**: this GPU supports Vulkan ray query and acceleration structures, and
   wgpu has an experimental ray-query feature. It could serve reflections on metal and wet ground, and faster probe
   updates. Risky (experimental in wgpu, modest ray throughput on an integrated chip), so it always needs the
   existing path as the fallback.

What wgpu does not give us, so we do not plan on it: async compute queues, variable rate shading, memory aliasing of
transient targets, XeSS.

### 6.4 Presets and the quality bar per preset

| Preset | Target | Render scale | What may scale down | Never dropped |
|---|---|---|---|---|
| Low | handheld, 1280x800 at 60 or 1920x1200 at 30 | 0.6 to 0.75 | shadow resolution and distance, AO off, clouds simpler, water reflections off, foliage density, view distance | |
| Medium | thin laptops | 0.7 to 0.8 | as Low, less | |
| **High (reference)** | 1920x1200 at 60 on the Arc 140V | about 0.8, upscaled | | |
| Ultra | discrete GPUs | 1.0 native, more samples | nothing | |
| all presets | | | | physically consistent lighting (same units, sky and sun agree), sun shadows, bounce light in some form, no visible detail-level popping in the review captures, no light leaks, stable image in motion (no shimmer) |

For High: in the fixed review views, the upscaled image must stay within a set FLIP difference of a native
16-sample reference (limit to be measured on today's pictures before it is fixed).

### 6.5 Measured automatically every wave

Pipelined frame rate and pacing (average, 95th, 99th percentile), per-pass GPU table (serialised), CPU per stage
(sim, culling and submission), GPU and system memory, start-up time, shader build time, draw calls and triangles,
picture comparison against references on the fixed views, the lighting checks (sky light in kilolux, leak test).
All of it in one JSON file per wave, compared by a script with the previous wave; a regression over 0.3 ms in any
pass or over the FLIP limit fails the wave's close-out.

## 7. Open questions from `docs/HANDOFF.md` section 6

| # | Question | Options | My recommendation |
|---|---|---|---|
| D9 | Recorded sound samples or synthesis only? | (a) keep synthesis; (b) CC0 recordings; (c) both | (c): recordings for what synthesis does badly (ambience, wind, foley, mechanical clicks), synthesis for variety (impacts, machines); every sound checked by earshot. Freesound needs an account to download, so that one is your call; Sonniss' free GDC bundles (royalty-free, not CC0) need none, to be confirmed |
| D10 | Colab for model generation and a neural rigger | (a) not now; (b) you run notebooks I prepare; (c) automated with your account | (a) now: wave 5 does not need it. Decide at wave 7a, when the auto-rigger port is compared |
| D11 | Multiplayer model | (a) co-operative, one authoritative host; (b) competitive with rollback | (a): fits fighting machines together, simpler, and the deterministic simulation still gives replays. Rollback only if you want player-versus-player |
| D12 | Does the gun feel right (bob speed, sight eye distance 0.28 m)? | needs you to play | Play with `tools/launch-kestrel.sh`, aim through the sight while walking and running, then tell me "bob faster / slower" and "sight closer / farther" |
| D13 | GPU fluid now or later; Effekseer or our own effects | | GPU fluid later (wave 6, with river crossings and vehicles in water; the frame has no room for it now). Effects: our own, because they must be lit by the same physical light and be authored as data an agent writes and checks; skip the Effekseer comparison unless you want a human effects editor |
| D14 | Which small game for the acceptance test | driving or exploration | Driving: it uses more new engine surface (vehicles, joints, gamepad input, vehicle cameras) and the test map has its courses from day one |

## 8. What changes in the roadmap if this is accepted

- Wave 5 opens with the reorganisation (section 2.8, steps 1 to 6) and the pipelined bench; extraction (old item
  5.7) moves from the end of the wave to the start, so terrain, streaming and culling land in the right crates.
- The testbed program (the 5 km test map) becomes a game folder of its own; the render lab shrinks as it grows.
- The performance rules of section 6 replace `ARCHITECTURE.md` section 6.
- Agent rules (`AGENTS.md`, the wave sheet) are rewritten for git worktrees and the new layout.
