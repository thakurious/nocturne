# Wave 4: water, light, weapon handling, engine documentation. Coordination sheet

Started 15 Dec 2026. Plan: `docs/ROADMAP.md` section 4. `R` below is the workspace root
`/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

Every agent reads this whole file, then its own specification in `docs/wave4/`, before touching anything.

## 1. Who owns what

| Id | Task | Specification | Owns (may create and edit) |
|---|---|---|---|
| W1 | Water surface: waves, reflection, refraction, foam | `docs/wave4/W1-water.md` | `crates/kiln_render/src/passes/water.rs`, `crates/kiln_render/src/water/**`, `crates/kiln_render/src/shaders/water*.wgsl`, `crates/kiln_render/tests/water.rs`, `crates/kiln_lab/src/waterscene.rs` |
| W2 | Simulated fluid (CPU reference solver) | `docs/wave4/W2-fluid.md` | `crates/kiln_fluid/**` (new crate) |
| W3 | Rifle: newer model, moving parts, reload | `docs/wave4/W3-weapon.md` | `crates/kestrel/src/viewmodel.rs`, `crates/kestrel/src/assets.rs`, `crates/kestrel/src/vx9_anim.rs` (new) |
| W4 | Engine documentation for agents, sample project | `docs/wave4/W4-docs.md` | `AGENTS.md`, `CLAUDE.md`, `docs/ENGINE_GUIDE.md`, `crates/*/README.md` (except `kiln_render`'s existing text), `crates/kiln_samples/**` (new crate) |
| W3b | Rifle, second pass: visible reload, aiming, fewer draw calls | `docs/wave4/W3b-weapon-rework.md` | same files as W3, plus `crates/kestrel/examples/sight_probe.rs` |
| W5 | Sound checking with earshot; sounds loaded from files | `docs/wave4/W5-sound.md` | `crates/kiln_audio/src/resample.rs`, `crates/kiln_audio/examples/wav_report.rs`, `crates/kiln_audio/tests/files.rs`, `docs/wave4/reports/earshot.md` |
| W6 | Scanned props pilot (Poly Haven, CC0): fetch, convert, detail levels, review pictures | `docs/wave4/W6-props.md` | `tools/fetch_polyhaven.py`, `assets/props/**`, `crates/kiln_asset/src/lod.rs`, `crates/kiln_asset/tests/props.rs`, `crates/kiln_samples/examples/props_review.rs`, `docs/wave4/reports/props.md` |
| W7 | Plant source test: drive TreeGen Studio headlessly, export 7 plants, check the engine can load them | `docs/wave4/W7-treegen.md` | `tools/treegen_export.mjs`, `assets/plants/**`, `crates/kiln_asset/tests/plants.rs`, `crates/kiln_samples/examples/plants_review.rs`, `docs/wave4/reports/treegen.md` |
| W1b | Water, second pass: full-spectrum ripples, sun glitter, real wave height, foam | `docs/wave4/W1b-water-rework.md` | same files as W1 |
| W1c | Water, third pass: sharp view of the bed through water, soft textured foam | `docs/wave4/W1c-water-polish.md` | same files as W1 |
| W3c | Rifle, third pass: mount the holographic sight and aim through it | `docs/wave4/W3c-optic.md` | same files as W3, plus `crates/kestrel/src/optic.rs` |
| W8 | Foliage materials: cut-out transparency, two-sided surfaces, wind data from imported plants | `docs/wave4/W8-foliage-materials.md` | `kiln_asset/src/glb.rs`; in `kiln_render`: `passes/prepass.rs`, `passes/shadows.rs`, `passes/forward.rs`, `shaders/prepass.wgsl`, `shaders/shadow_depth.wgsl`, `shaders/forward.wgsl`, `shaders/material_textures.wgsl`, `culling.rs`, `resources.rs`; `kiln_samples/examples/plants_review.rs` |
| W9 | Trial of VoxaGame's local auto-rigger on real humanoid meshes (report only) | `docs/wave4/W9-rigger-trial.md` | `docs/wave4/reports/rigger.md`, `captures/w4-W9/**`, `tools/rigger_trial/**` |
| W10 | Scanned props drawn in the game level in place of code-built crates, barrels and rocks (visual only) | `docs/wave4/W10-props-in-level.md` | `crates/kestrel/src/prop_models.rs`, `crates/kestrel/src/scene.rs` |
| W11 | A reservoir of water in the game level | `docs/wave4/W11-reservoir.md` | `crates/kiln_procgen/src/level/reservoir.rs`; water lines in `crates/kestrel/src/game.rs` |
| L | Lighting: bounce light, reflections, night | (orchestrator, not delegated) | everything else in `crates/kiln_render/**`; while W8 runs the lighting owner stays out of the files listed for W8 |

Later in the wave, after these land: sound files and sound checking, models pilot, effects comparison, fluid
rendering, water in the game level.

**Files outside your row are read-only for you.** The only exceptions are listed in your own specification under
"Shared files you may add lines to". In a shared file you may ADD lines and nothing else: never change or delete
an existing line, and put the comment `// W4-<id>` (for example `// W4-W1`) at the end of every line or above
every block you add. If you believe an existing line in someone else's file must change, do not change it: write
the exact change you need in your final report and work around it.

## 2. Hard rules (breaking one of these fails the task)

1. **No deleting, no resetting.** This workspace is not a git repository, so nothing can be undone. Never run
   `rm -rf`, `cargo clean`, `git` anything, `cargo update`, or any command that deletes or rewrites files you do
   not own. Never change a dependency version. New dependencies: only those named in your specification.
2. **Machine courtesy.** The owner works on this laptop while you run.
   - Prefix every cargo command with `nice -n 10`. Run one heavy command at a time.
   - Build and test only your own crate: `-p <crate>`. Never `--workspace` except the one final check in section 5.
   - cargo is capped at 3 jobs and 2 test threads by `.cargo/config.toml`. Do not override it.
   - **GPU lock.** Wrap EVERY command that creates a GPU device (captures, benches, GPU tests, anything in
     `kiln_lab`, `kestrel --capture/--bench/--selftest`, `kiln_render` tests) like this:
     `flock R/target/gpu.lock nice -n 10 cargo ...`. Two GPU programs at once crash the driver.
   - Benchmarks run for 4 seconds or less. No windows, no mouse grab, no audio playback.
   - Always build with `--release`.
   - **Never leave the build broken.** Other agents compile crates that depend on yours. Make changes in steps
     that each compile; check with `nice -n 10 cargo check --release -p <your crate>` after each step. If a crate
     you do NOT own fails to compile, do not touch it: wait 5 minutes and try again, up to 6 times, then report it.
3. **Scratch files** (captures you do not need to keep, logs, downloads) go under `/data/kestrel-scratch/w4-<id>/`.
   Pictures meant for review go under `R/captures/w4-<id>/`.
4. **Other projects are off limits.** Do not read, copy from or write to `/data/stealth-game`,
   `/data/stealth-game-characters`, `/data/jungle-test`, `/data/gamedev`. Everything you need from them is already
   in `R/assets/`. The guide library `/data/blueprintbin/library` is read-only.
5. **No accounts, no paid services, no logins, no API keys.** No network access except `cargo` fetching a crate
   your specification names. Never put the owner's name, email or project details in any request.
6. **Do the work yourself.** Do not start other agents.
7. **Honest reporting.** Report what you ran and what it printed. If a test fails, say so and paste the failure.
   If you did not do something, say so. You probably cannot view images: if so, say it once in your report, never
   describe how a picture looks, and report the numeric checks your specification asks for instead. The
   orchestrator looks at the pictures.

## 3. Engine conventions (all code must follow these)

- Right-handed, +Y up, -Z forward, metres, seconds, radians. Column vectors, `glam` types.
- Depth is reverse-Z with an infinite far plane: near = 1.0, far and sky = 0.0, compare `Greater`.
- Colour is scene-linear HDR in `Rgba16Float`, pre-exposed: multiply radiance by `G.exposure.x` when writing.
- Light units: illuminance in kilolux, luminance in kilonits, intensity in kilocandela.
- The simulation runs at a fixed 60 Hz (`kiln_core::SIM_DT`). Anything random uses `kiln_core::Rng` with a seed:
  the same seed must give the same result on every run.
- No `unsafe` unless your specification says so. No panics on bad input in library code: return `Result` or clamp.
- Code comments say WHY, in plain sentences. No decorative banners.

## 4. Quality bar

The owner's bar: high detail, high fidelity, grounded realism, nothing cartoonish or cardboard. Target frame rate
is 60 FPS at 1920x1200 on an Intel Arc 140V integrated GPU, where the frame already uses about 12 to 14 ms of GPU
time. Every task has a time budget in its specification; measure it and report the number. Nothing may be
reported as final if it misses its acceptance criteria: say plainly what is missing.

## 5. Finishing

Your task is finished only when all of these are true:

1. Every acceptance criterion in your specification is met, or listed as not met with the reason.
2. `nice -n 10 cargo test --release -p <each crate you changed>` passes (GPU tests under the GPU lock).
3. One final `nice -n 10 cargo build --release --workspace --all-targets` succeeds. If it fails in a file you do
   not own, do not fix that file: report the error text.
4. Your code adds no compiler warnings.
5. You wrote `docs/guide-notes/wave4-<id>.md`: for each guide from `/data/blueprintbin/library` you used, its
   path, what you took from it, what was missing or wrong, and a rating from 1 (no help) to 5 (could build from
   it directly).
6. You appended one line to section 6 below.

Your final message must use exactly these headings: `Built`, `Files changed`, `Commands run and results`,
`Measurements`, `Not done or uncertain`, `Changes needed in files I do not own`.

## 6. Status board (append one line when you finish: id, date, one sentence, test counts)
- 15 Dec W4 (docs): wrote AGENTS.md, CLAUDE.md, docs/ENGINE_GUIDE.md (with 15 Gaps), 14 crate READMEs plus kiln_samples, crates/kiln_samples (7 examples, tests/samples.rs 5 passed) and tools/check_docs.py; all samples verified including GPU render_scene and mini_game under the lock, checker exits 0.
- 15 Dec W5 (sound): added WAV PCM 8/16/24/32 + float32 parsing, band-limited Kaiser-sinc resample, SoundBank::override_from_dir with OverrideReport and loop seam check, wav_report example and tests/files.rs (9 passed; all kiln_audio tests pass); evaluated earshot 1.0.0 offline (installed in scratch venv, 1.1 GB models, 75 describes 0 errors) and wrote docs/wave4/reports/earshot.md with 16 candidates kept in scratch.
- 15 Dec W3 (weapon): kestrel now loads the 32-part vx9_next rifle (31 parts drawn, 31,737 triangles, 2048 px hero set unchanged at 16.8 MB), animates it with pure `vx9_anim::rifle_part_poses` (fire cycle, empty/tactical reload, bolt release), re-times `reload_key`, adds `reload_empty`/`reload_tactical` scripts and 27 review captures in `captures/w4-W3/`; kestrel tests 75 passed (58 old + 17 new), kiln_asset 36 passed, kestrel_sim 63 passed, `--selftest` failures 0, workspace build ok.
- 15 Dec W3b (weapon second pass): merged static rifle parts into one mesh plus 13 moving/hideable instances (14 drawn, 31,737 triangles unchanged; idle capture diff 5/1,600,000 pixels > 6/255), replaced the pulse rifle reload track with a raised/rolled visible reload (enter 0.24 s, A1-A7 tested at 1/60 s), added `sight_probe` and stopped Task 2 because the raised rear sight is a solid block with no opening (B1-B6 not met, B7 hip root unchanged); kestrel tests 81 passed, `--selftest` failures 0, bench draw calls 619.3 -> 585.3, pictures in `captures/w4-W3b/`.
- 15 Dec W2 (fluid): new `crates/kiln_fluid` CPU MLS-MPM solver with box/sphere/plane colliders, deterministic 1/3-thread chunked accumulation, 9 acceptance tests passed (100.5 s; rest max speed 0.031, dam front 2.60 m/s, energy ratio 1.000, containment 0, hashes equal), dam_break/pour examples wrote 17+25 PNGs and `stats.json` to `captures/w4-W2/`, bench mean 5.9/35.2/106.5/264.6 ms at 4,752/19,836/50,000/99,200 particles; guide notes in `docs/guide-notes/wave4-W2.md`. // W4-W2
- 15 Dec W7 (plants): drove TreeGen Studio 2.15.0 offline/headless with `tools/treegen_export.mjs` (software Chromium, zero network requests, 7 plants × 14–16 exports in 6.3–22.4 s each), copied 7 LOD0 GLBs (60.98 MB) to `assets/plants/` with `LICENSES.md`, inspected raw exports incl. 5×5×192 impostor atlases and wind data, measured determinism (GLB/glTF/OBJ/PLY/STL/PTT/TGE1 byte-identical; ZIP timestamps/FBX bytes differ), added `crates/kiln_asset/tests/plants.rs` (1 passed, 7 ignored with data-loss reasons; `--ignored` 7/7 passed), `crates/kiln_samples/examples/plants_review.rs` (15 PNGs 1600×1000, 0 GPU errors), `docs/wave4/reports/treegen.md` verdict works with limits, guide notes `docs/guide-notes/wave4-W7.md`; review pictures in `captures/w4-W7/`. // W4-W7
- 15 Dec W1 (water): directional JONSWAP band-tile waves (CPU + GPU tiles agree to 0.17 mm), GPU water pass with refraction, absorption/scatter, caustics, foam, fresnel/sky/sun/local reflections, 257x257 camera-snapped mesh and lab sea/pond scenes; 14 water tests + 86 unit + 5 headless pass, water bench 1.31-1.34 ms at 1920x1200 High (copies+band tiles included), 18 review captures in `captures/w4-W1/`, guide notes in `docs/guide-notes/wave4-W1.md`.
- 15 Dec W6 (props): `tools/fetch_polyhaven.py` list/fetch/convert brings 11 CC0 Poly Haven models (2 crates, 2 steel drums, 3 Karoo boulders, dead trunk, dry bush, jerrycan, tool box) into `assets/props/` as one GLB each with albedo/normal/ORM PNG and a LICENSES.md (29.7 MB downloaded, 57.7 MB of assets), `kiln_asset::lod::build_lods` makes attribute-aware LODs with meshopt 0.7 (2 to 5 levels per prop, 317 ms for all eleven, worst surface deviation 0.74 % of prop size), and `props_review` renders 57 pictures to `captures/w4-W6/` with `gpu_errors` 0 in 32.4 s (11 hero layers at 1024 px = 46.1 MB); kiln_asset 48 tests passed (35 unit + 8 new props + 5 weapons), kiln_samples 5 passed, report in `docs/wave4/reports/props.md`. // W4-W6
- 15 Dec W8 (foliage materials): loader reads MASK/BLEND alpha cutoff, doubleSided and `_WIND` (weight x flexibility into colour alpha, `has_wind`, one warning per skipped custom attribute); renderer adds 4 pipeline variants (opaque/cut-out/two-sided/cut-out+two-sided), mip-scaled alpha test in prepass/shadow/forward, back-face normal flip and transmitted sunlight, alpha-preserving BC7 for cut-out albedo, and per-variant batching; F1-F8 tests plus kiln_render 121 passed (86 unit + 7 foliage + 5 headless + 23 water), kiln_asset 58 passed, kestrel 91 passed, kiln_lab 11 passed, G1 four captures bit-identical, plants_review wrote 22 PNGs (1600x1000, `gpu_errors` 0) to `captures/w4-W8/`; G3 bench after mean 13.30 ms vs before 11.11 ms under host load (all passes scaled together, see report). // W4-W8
- 15 Dec W1b (water second pass): split each band into 4 log-wavelength sub-ranges with spectrum-integral variance conservation and stratified high-k selection, added Cox-Munk missing-slope roughness, fixed the grid's band-0 loss with a 7 m plateau to ~240 m, rewrote shore foam as depth-keyed wave-anchored shoreward-drifting lace with a waterline line and retuned crest foam, moved `sea_low` and made the lab beach 1-in-12; 9 new tests T1-T9 + 14 existing water tests pass (23), kiln_render 86+5 and kiln_lab 11 pass, water bench 1.29/1.21/1.17 ms at 1920x1200 High, 24 pictures in `captures/w4-W1b/`. // W4-W1b
- 15 Dec W3c (weapon optic): mounted the HX-2 holographic sight on `OpticMount2` (one merged opaque mesh + own 2048 px hero set, hero 16.8 -> 33.6 MB = +16.8 MB; glass windows not drawn), folded the rear sight, added the unlit 65 arc-min ring / 2 arc-min dot reticle (64 segments, hidden below aim_blend 0.6, eye-box fade, sway-free) and hid stock_slider + stock_release_lever + front_sight_post + barrel front-sight housing while aiming; eye relief 0.28 m kept (D4 grid 5.2 %, max visible z -0.095 m), D1-D7 tests + fallback pass, kestrel 91 tests passed, selftest failures 0, pictures in `captures/w4-W3c/`. // W4-W3c
- 15 Dec W9 (rigger trial): ran VoxaGame's unchanged local auto-rigger (commit 8cdf212, driver deps --ignore-scripts only in scratch) on its synthetic fixture (22 joints, 10 clips, 0.222 s) and 8 real CC0 meshes; verdict usable with limits, 5 verified (realistic male/female, stylized male, 5k and 250k tris; all skeleton thresholds pass), 3 refused (stylized female fused_legs, male+shirt+backpack detached_large_island, gothic statue static-preview), heavy_attack volume loss 5.7-7.6 % and armpit spikes up to 23.3 cm; 36 pictures in `captures/w4-W9/`, drivers in `tools/rigger_trial/`, report in `docs/wave4/reports/rigger.md`, guide notes `docs/guide-notes/wave4-W9.md`. // W4-W9

- 15 Dec W1c (water third pass): refraction offset now runs from a smooth band-0/1/2 normal with the 0.08*depth and 2%-screen limit, unresolved short-wave slope variance blurs the refracted bed sample (4 taps, <= 2 px, zero below 0.15 m), foam is continuous 0-1 with a Worley bubble texture, 0.5..0.75 albedo and a 256x256 Rgba16Float band-1 water crest history (tau 1.5 s); U1-U9 implemented (U8 via T7/T8 counting coverage > 0.5) and all 23 existing + 8 new water tests pass (31), water bench 1.0368/1.0816/1.0356 ms at 1920x1200 High, 23 pictures in `captures/w4-W1c/`. // W4-W1c
- 15 Dec W11 (reservoir): one 22x12 m concrete basin (0.4 m walls 1.3 m above ground, floor slab, 1.2 m apron, access ladder) deterministically placed off the roads/pad and 6 m from statics (default seed at (60, -38), water surface 0.95 m, depth 0.95 m), walls/floor have colliders, nav blocks the basin and routes around it, POI/view `reservoir`; kiln_procgen 43 lib + 14 level + 3 meshkit pass, kestrel 95 pass, kestrel_sim pass, kestrel_enemies pass, headless-sim failures[], selftest failures 0, bench water pass ~0.59 ms, 7 pictures in `captures/w4-W11/`. // W4-W11
- 15 Dec W10 (props in level): kestrel draws the two steel-drum scans (`Barrel_01` for explosive barrels, `barrel_03` for ordinary ones) and `namaqualand_boulder_03`/`_06` in place of `boulder0`/`rubble0` and `boulder3`/`rubble3` (22 rock instances); every other mapping (both wooden crates, `boulder_05`, `boulder1/2/4`, `rubble1/2/4`) fails the 15%/30% fit rule and stays code-built, each listed in the startup log; `--set props=0` turns the replacement off, kestrel 96 tests passed (4 new: A1 fits, A2 choice, A3 missing assets, view framing), kestrel_sim 63 and kiln_procgen 60 passed unchanged, `--selftest` failures 0, bench 14.137 vs 14.171 ms GPU (props vs code-built, 3 alternating pairs), 20 pictures in `captures/w4-W10/`. // W4-W10

## 7. Lighting track (orchestrator's own work; agents do not touch this)

Plan (`docs/ROADMAP.md` 4.3). Design decisions so far:

- **Tracing on the CPU, lighting on the GPU.** `crates/kiln_trace` (new, 15 Dec): `MeshBvh` per mesh (binned SAH),
  `Scene` over instances, closest hit and occlusion. 6 tests against brute force. Measured on one thread:
  1.5 million rays/s on a 200,000-triangle mesh, 1.8 million rays/s on 2,000 instances (3.8 million triangles);
  mesh build 90 ms per 200,000 triangles.
- **Probes that remember, then get re-lit.** A probe stores, for a fixed set of directions, the distance, surface
  colour and normal of what it sees (traced once per probe, on background threads, static geometry only). Each
  frame a compute pass re-lights a share of those stored surface points from the sun (shadow map), the lamps,
  the sky for rays that missed, and last frame's probe light at the hit point (so light bounces more than once),
  then folds the result into a small irradiance record per probe. Stored distances give the visibility weights
  that stop leaks through walls.
- Nested grids around the camera so it scales to the 5 km map; moving objects receive, do not contribute.

Done 15 Dec: `kiln_trace::probes` (`ProbeGrid`, 64 directions x 16 fixed rotations, `trace_probes` on scoped
threads, probes inside geometry marked invalid, probes too close to a surface nudged away, filtered distance map
per probe). 6 more tests: even direction set, sealed room fully seen with correct colours and normals, probe in a
wall invalid, result identical for 1, 3 and 7 threads. Measured on the real level (`cargo run --release -p
kiln_trace --example level_probes`): 4,225 instances, 2.49 million triangles; all mesh trees built in 0.82 s; a
64 x 6 x 64 grid (24,576 probes, 1.57 million rays) traced in 0.88 s at 2 m spacing and 0.60 s at 6 m spacing on
3 threads. Storage per such grid: 25 MB of surface records plus 13 MB of distance maps (to be halved by packing).
So a whole grid can be re-traced in the background in under a second when the camera moves on: no baking step.

Next steps, in order: (1) done, see above;
(2) `kiln_render::gi`: GPU buffers, re-light compute pass, sampling in `ambient.wgsl` behind a setting, debug
views; (3) lab captures at six times of day with and without, cost per pass; (4) night pass; (5) reflections;
(6) lighting test suite and the reference path tracer. Steps 2 onward edit shared renderer files, so they wait
until W1 (water) has finished its additions to `kiln_render/src/lib.rs` and `settings.rs`.

Findings for the lighting track from the reviews of 15 Dec (to do, in this order, before or with step 2):

1. **Sky reflections are about 2.8 times too dark.** The water agent measured that `ambient_radiance()` (the
   analytic dome in `lighting.rs`, used for every glossy reflection) is about 2.8 times darker than the sky the
   sky pass draws from its LUTs; it worked around it with a factor in `water.wgsl` (`sky * 2.83`). Fix at the
   source: one small sky radiance map per frame, derived from the same atmosphere model the sky pass uses, read
   by reflections, by water, and by the probe re-light for rays that reach the sky. Then remove the factor.
2. **Clouds are a band of dots in captures of open scenes** (every lab picture with a clear horizon): the cloud
   pass has not converged after a camera cut. Either converge it in the first frame or hide the dither.
3. **No cut-out transparency**: scanned bushes and generated leaves draw as solid cards. Needed for foliage:
   alpha test in the prepass and shadow pass, two-sided shading.
4. `upload_mesh_lods` keeps 4 levels; the props pipeline builds up to 5.
5. Cloud shadow inside `sun_shadow` costs about 0.15 ms on a full-screen water pass (16 hash calls per pixel).
6. Add the water shaders to the shader validation list in `shader.rs`.

Sky brightness mismatch, measured 15 Dec (`cargo run --release -p kiln_render --example sky_compare`). The sky
that is DRAWN (physical model in `atmosphere.rs`, same formulas as the sky LUTs) and the light the scene is LIT
with (`lighting.rs`, a separate hand-tuned model) disagree:

| Noon, sun 70 degrees up | Lit with (`lighting.rs`) | Drawn sky (`atmosphere.rs`) | Real clear day |
|---|---|---|---|
| Sky light on the ground, klx | 19.5 | 40.2 | 15 to 25 |
| Zenith luminance, kilonits | 5.8 | 10.5 | 4 to 8 |
| Horizon luminance away from the sun, kilonits | 9.9 | 28.8 | 10 to 20 |
| Direct sun on the ground / sky light | 5.1 | 2.35 | 4 to 6 |

So the lighting numbers are realistic and the drawn sky is about twice too bright overall and three times too
bright at the horizon (it uses 5 times the standard haze). This is why skies look washed out and white at the
horizon in captures, and why the water agent needed a 2.83 factor. Plan: (a) reduce the haze in the atmosphere
constants (CPU and the hand-copied WGSL) until the drawn sky delivers 18 to 24 klx at noon; (b) make
`SkyLight` take its sky illuminance, ambient cube and reflection colours from `atmosphere::sky_radiance`
(added today, covers the whole dome), so the two can never drift apart again; (c) remove the water factor;
(d) re-check exposure and review captures at six times of day. This changes every picture, so it waits until
the tasks that compare against reference pictures (W8) have finished.

Direct measurement of the sky as drawn on the GPU (`flock target/gpu.lock cargo run --release -p kiln_render
--example sky_measure`: the sky rendered next to unlit patches of known luminance, clouds off):

| Hour | Direction | Sky as drawn, kilonits | Dome used for lighting and reflections | Ratio |
|---|---|---|---|---|
| 13.0 | near zenith | 16.2 | 5.8 | 2.8 |
| 13.0 | horizon away from the sun, 5 degrees up | 21.0 | 7.5 | 2.8 |
| 8.0 | near zenith | 8.5 | 4.6 | 1.8 |
| 8.0 | horizon | 14.4 | 6.0 | 2.4 |
| 17.3 | near zenith | 5.3 | 2.8 | 1.9 |
| 17.3 | horizon | 9.1 | 3.7 | 2.5 |

A real clear-sky zenith at noon is 4 to 8 kilonits, so the drawn sky is two to three times too bright (the GPU
is brighter at the zenith than the CPU oracle in `atmosphere.rs`, 16.2 against 10.5, so the two also disagree
with each other). Next: find where the sky LUT path gains the factor (`sky_luts.wgsl` multi-scattering, the
`G.celestial_sun.w` scale, the 5x haze), bring noon zenith to 5 to 7 kilonits and sky light to 18 to 24 klx,
then tie `SkyLight` to the same model. The `foliage` review also shows what the dark ambient costs: leaves in
shade are nearly black.

**Cause found (15 Dec):** `shaders/sky_luts.wgsl`, `cs_multiscatter`. The second-order radiance is summed over the
sphere (`l2 = sum_l * w`, `w = 4*pi/64`) but never multiplied by the isotropic phase `1/(4*pi)` for its own
re-scattering, so the multiple-scattering term `psi_ms` is 4*pi (12.6 times) too large. (The transfer factor
`f_ms` on the next line is right: it carries the `1/(4*pi)` inside the integrand.) Multiple scattering should add
some 10 to 20 percent to a clear sky; at 12.6 times that it roughly doubles to triples the sky, which is the
measured error. Fix: `let l2 = sum_l / 64.0;`. Then: re-run `sky_measure`; replace the CPU oracle's constant
`multi_scatter_factor()` (0.42, tuned against the broken LUT) with a value that matches the corrected GPU sky;
remove `sky * 2.83` from `water.wgsl`; re-check fog and aerial perspective (they read the same LUT), exposure,
and the six-times-of-day review captures. Held until W1c (which owns `water.wgsl`) has finished.

**Sky fix landed (15 Dec, after W1c finished).** Two errors corrected, a third thing aligned:
1. `sky_luts.wgsl` `cs_multiscatter`: `l2 = sum_l / 64.0` (was `sum_l * 4*pi/64`): multiple scattering was 12.6
   times too strong.
2. Haze absorption (`sky_common.wgsl` `MIE_ABSORB`, `atmosphere.rs` `MIE_ABSORB_PER_M`): now 0.444e-6 per metre
   times the haze scale (extinction minus scattering); it had held the extinction value 4.40e-6, so haze absorbed
   half the light it met.
3. `lighting.rs`: sky light levels and the dome's zenith-to-horizon shape refitted to the corrected drawn sky.
   `water.wgsl`: the `* 2.83` factor removed.

Measured after (`sky_measure`): the drawn sky delivers 15.3 klx at noon and the lighting model uses 15.6; over the
day the two agree within 3 to 8 percent (before: the drawn sky was 1.8 to 2.8 times too bright). Noon zenith about
6 kilonits, horizon 9.5. Tests: `kiln_render` 86 + 7 + 5 + 31 pass, `kestrel`, `kestrel_present`, `kiln_lab` pass.
One water test's limit was wrong and was corrected (T9: water grazing toward the far bank may be up to 3 times
brighter than dark ground at night, because it mirrors the sky; the 10 percent limit stays for steep views).
Reviewed captures of the level at 07:00, 13:00, 17:30, 18:36 and 23:00 and of the sea and pond: deeper blue
sky, more contrast and colour, crisper distant cliffs, no pale band at the horizon.
Still open: the CPU oracle's constant `multi_scatter_factor()` (0.42) in `atmosphere.rs` was tuned against the
broken LUT and no longer matches the GPU sky's shape; replace both the oracle and the hand-fitted dome with one
sky radiance map computed on the GPU from the LUTs (also needed by the probe re-light).

**Bounce light, first version landed in the renderer and the lab (15 Dec).**
- `kiln_trace::probes`: `lamp_radiance`, `relight`, `ProbeIrradiance` (six irradiance colours per probe; an earlier
  spherical-harmonic form went negative next to strong one-sided light and was dropped). 9 probe tests, including
  the leak test (a sealed room stays exactly black with sun and sky outside), coloured bounce through an opening,
  more light with each bounce but converging, a lamp blocked by a roof.
- `kiln_render::gi`: `GiSource::build` (static meshes, instances, average surface colours, lamps), a worker thread
  that traces and re-lights, two nested grids of 64 x 8 x 64 probes (2 m following the camera, 8 m over the whole
  scene), one 384 x 16 x 64 `Rgba16Float` texture (3 MB), `Renderer::set_gi_source` / `gi_pending`. Re-lights when
  the sun or sky changes by more than about 0.4 degrees or 3 percent, then twice more so bounces settle.
- `ambient.wgsl`: probe light replaces the world-wide ambient cube where a grid covers the point (three texture
  reads per grid), fades to the old ambient outside and until data arrives; sky reflections dim by how much of the
  sky the probes say is visible. `lighting_bindings.wgsl` binding 11; `LIGHT_WORLD` set by the forward pass.
- Lab: `--set gi=0..3`; captures wait for `gi_pending` to clear. Four level views traced, lit and captured in 27 s.
- Measured (alternating bench, lab level, 1920x1200 High): forward pass 6.27 ms with, 6.20 ms without: about
  0.1 ms. By day about 40 percent of pixels change (shade no longer gets a flat fill; mean brightness down 1 to
  4 percent); at night 6 to 11 percent change (lamp spill). No leaks or blotches seen in 8 reviewed pictures.
- Not done yet: the game (`kestrel`) does not hand over its scene yet (waiting for W10 and W11, which own
  `scene.rs` and `game.rs`); a GPU test of the shader path; an interior review view; dynamic lights do not bounce;
  the fine grid shows the coarse grid's light for the second or so it takes to re-trace after moving 16 m.

**15 Dec, later.** W11 (reservoir) reviewed and accepted: a 22 x 12 m concrete basin in the compound with water,
solid walls, navigation routed around it; pictures at four times of day look right. Two of six test seeds find
no free site and get no reservoir (by the rules). Then, by the lighting owner:
- Bounce light now runs in the game: `Game::new` hands the level to `Renderer::set_gi_source`; `--set gi=0..3`;
  game captures wait for it to settle. `kestrel` 95 tests pass.
- Scene reflections in water: `water_scene_reflection` in `water.wgsl` marches the mirror ray through the depth
  copy (16 / 24 / 32 steps by `ssr_quality`, three bisection steps) and shows the colour copy where it lands,
  fading at screen edges and on rough water; the sky elsewhere. `--set ssr=0..3` in the lab and the game. Seen in
  captures: the lamp post, cylinders and the far bank mirror in the pond. Water pass 1.7 ms with it (measured
  while another agent was building; budget 1.6 ms; re-measure when quiet). 31 water tests pass.
- Not done: reflections on metal and wet ground (needs a pass of its own outside the water shader).

## 8. Wave 4 close-out (15 Dec 2026)

All delegated tasks are back; nothing is running. Workspace builds; 275 tests pass across `kiln_render`,
`kiln_trace`, `kestrel`, `kiln_lab`, `kestrel_present`; the headless game run is clean; `check_docs` passes.

| Roadmap item | State |
|---|---|
| 4.1 Water surface | Done: sea and pond, wind-driven waves, depth colour, refraction, shore foam, glitter, scene reflections (water only), a reservoir in the level. Open: crest foam at 15 m/s repeats every 61 m; the pond looks pool-blue |
| 4.2 Simulated fluid | CPU reference solver done and tested; 3,500 particles fit the frame on the CPU; thin walls leak. GPU version not started: decision moved to the engine review |
| 4.3 Light | Sky brightness fixed at the source (two atmosphere errors) and lighting refitted; bounce light from probes in the lab and the game (leak test passes; 0.17 ms by alternating bench); water mirrors the scene. Not done: reflections on metal and wet ground, a night pass (night-vision colour response, explosion white-out), the lighting test suite beyond the probe tests, the reference path tracer, one GPU sky map shared by ambient and reflections |
| 4.4 Weapon handling | Newer 32-part rifle with bolt cycle, visible reload, holographic sight with reticle. Not done: effects polish (smoke, many explosions) |
| 4.5 Models | Poly Haven pipeline with detail levels (11 props); barrels and 22 rocks replaced in the level; plant source proven (7 plants) with cut-out leaves, two-sided surfaces and wind. Not done: the four plain weapons and a machine; crates (the scans do not fit) |
| 4.6 Sound | Sounds from files, resampler, earshot verdicts on all 67 sound kinds. Open: the owner's decision on recorded samples |
| 4.7 Effects comparison (Effekseer) | Not started: moved to the engine review as a build-or-adopt decision |
| 4.8 Engine documentation | Done, with a checker and seven runnable samples; needs a refresh for what wave 4 added (water, bounce light, foliage, props, the ray tracer) |

**Frame time, quiet machine, full game, 1920x1200 High** (`kestrel --bench --seconds 4`, three runs each):
dynamic resolution off 55.7 to 56.1 FPS (frame 17.9 ms, GPU 15.5 ms); dynamic resolution on 60.9 FPS. Wave 3
measured 64.6 FPS with it off. So the wave's "still holds 60 FPS" criterion is NOT met at native resolution: the
frame gained about 3 ms on the bench route (water in view about 1.0 ms, more triangles from props and the
reservoir, 28 more rifle pieces, bounce light 0.17 ms). Largest passes: forward 5.9, TAA 1.6, shadows 1.4, AO 1.3,
prepass 1.0, water 1.0, post 0.9, clouds 0.75, sky and fog 0.7.
Method note: separate runs differed by up to 0.9 ms for the same build; only the alternating `--ab` bench gave
usable per-feature numbers (it showed bounce light at 0.17 ms where separate runs suggested 1 to 1.7 ms).

**Carried into the engine review / next wave:** the frame budget above; one hero texture size per renderer (props
at 1024 px are stored at 2048 px so the rifle keeps its 2048 px set: +67 MB and about 4 s of start-up);
`upload_mesh_lods` keeps 4 levels; scatter and static scene data is described three times (level, renderer, bounce
light); `gi_source` exists in both the lab and the game; no version control; the items marked not done above.
