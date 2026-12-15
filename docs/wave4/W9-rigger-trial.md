# W9: trial of VoxaGame's local auto-rigger on real humanoid meshes

Read `AGENTS.md` and `docs/WAVE4.md` first, then `docs/ROADMAP.md` section 12 (what is already known about this
project). `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Question this task answers

The repository https://github.com/VoxaAILabs/VoxaGame (Apache-2.0) contains a local auto-rigger in
`packages/core/src/humanoid-rig/`: static humanoid mesh in, the same mesh out with a 22-joint skeleton, skin
weights and ten animation clips. Its own tests use synthetic meshes only. We are considering porting it to Rust.
Before that we need evidence: **does it work on real humanoid meshes, how good is the result, and where does it
break?** The result is a report with numbers and pictures. "It fails on X because Y" is a useful result.
Nothing in the engine is changed by this task.

## Network exception (this task only)

1. `git clone --depth 1 https://github.com/VoxaAILabs/VoxaGame` into `/data/kestrel-scratch/w4-W9/VoxaGame`.
   Record the commit hash.
2. Node packages, installed ONLY inside `/data/kestrel-scratch/w4-W9/`, ALWAYS with `--ignore-scripts` (no
   package may run an install script), at most 1.5 GB of downloads. First try a small driver folder
   (`/data/kestrel-scratch/w4-W9/driver/`) with only what the rigging folder imports (read its imports and the
   repository's `package.json` files for the versions: the `@gltf-transform/*` packages, a Draco decoder, and a
   TypeScript runner such as `tsx`). Only if that cannot work, run the repository's own install for the one
   package that contains the rigger (`pnpm install --ignore-scripts --filter <that package>...`). Never start the
   desktop app, never download Electron, never run `postinstall`.
3. Test meshes (all must be CC0 or public domain; record the licence text and URL for each):
   - Blender Studio's "Human Base Meshes" asset bundle (CC0), linked from https://www.blender.org/download/demo-files/
     (asset bundles). Download the bundle from the URL that page gives.
   - Poly Haven, through the existing `R/tools/fetch_polyhaven.py` (`list`, `fetch`): one or two models that are
     humanoid figures (statues, mannequins) if any exist.
4. Nothing else. No accounts, logins, API keys or payments. Do NOT use the hosted Voxa3D service or any other
   hosted service. Never put a person's name, an email address or this project's paths in a request.

## Tools on this machine

Node 22, `pnpm`, `npm`; Python 3 with Pillow and numpy (run your own scripts without `-I` if they need numpy);
Blender 5.3 at `/home/saurabh/.local/bin/blender` (run headless: `blender -b --python script.py`; render with
Cycles on the CPU, 3 threads, 24 samples, so the GPU is not used; if you ever use a GPU renderer wrap it in the
GPU lock). Prefix everything with `nice -n 10`. One heavy process at a time.

## Files

You own: `R/docs/wave4/reports/rigger.md` (new), `R/captures/w4-W9/**` (new), `R/tools/rigger_trial/**` (new:
your driver and measurement scripts, so the trial can be repeated), everything under `/data/kestrel-scratch/w4-W9/`.
You may not edit anything else in `R` (except the two standard additions at the end: guide notes and one status
line). Do not copy VoxaGame source files into `R`: your scripts import them from the clone.

## Steps

1. **Read the rigger first** (`engine.ts`, `types.ts`, `pose-fitter.ts`, `voxel-skinner.ts`, `retarget-ik.ts`,
   `glb-baker.ts`, `glb-geometry.ts`, and its two test files). Write down its public entry point, options
   (`targetHeightMeters`, `facingYawDeg`, `landmarkOverrides`, grid size), result modes (`local-autorig`,
   `needs-pins`, `static-preview`, error codes) and input limits.
2. **Driver** `R/tools/rigger_trial/rig.mjs` (or `.ts`): `node ... rig <input.glb> <output.glb> [--yaw DEG]
   [--pins file.json]`, printing one JSON line: mode, diagnostics, seconds, joints with positions, counts. Prove
   it works by rigging the repository's own synthetic test humanoid (build it with the test fixture function) and
   getting the same result the repository's pipeline test expects (22 joints, 10 clips).
3. **Test set**, exported to static GLB with Blender where needed (metres, +Y up, facing the direction the rigger
   expects: find out which and say so), each under the rigger's limits:
   a. the synthetic fixture (baseline);
   b. at least three base meshes from the Blender bundle: a realistic male, a realistic female, and one stylised
      or child-proportioned body, in the pose they come in (report whether it is A-pose or T-pose);
   c. the realistic male again with arms lowered to 20 degrees from the body, and again with arms at 60 degrees
      (pose it in Blender with its own rig if the bundle has one, otherwise skip and say so);
   d. the realistic male with simple "clothing" added in Blender: a separate shirt mesh (the torso and upper arms
      duplicated and inflated by 1.5 cm) and a rigid box "backpack" touching the back;
   e. the realistic male decimated to about 5,000 triangles, and subdivided to about 250,000;
   f. one mesh that must be refused: a Poly Haven statue or, if none, the male mesh with legs merged into a column.
4. **Measure every result** (script `R/tools/rigger_trial/measure.py`, reading the output GLB):
   - Skeleton: every joint lies inside the mesh or within 2 cm of its surface (state how you test "inside");
     left and right joints are mirror images within 2 percent of body height; ratios upper arm / forearm and
     thigh / shin are between 0.8 and 1.3; wrist joints are within 4 percent of height from the mesh's hand
     region; ankles within 4 percent of height of the floor contact.
   - Weights: every vertex's weights sum to 1 within 1e-4 and use at most 4 joints; share of left-arm vertices
     (by position) with more than 0.01 weight on any right-side or leg joint; the same for legs against arms;
     for each limb segment the share of its vertices whose strongest joint is the anatomically right one.
   - Deformation: apply three poses by linear blend skinning with the weights (your own numpy code): the mid-
     stride frame of `walk`, the top of `jump`, and the impact frame of `heavy_attack` (take the joint transforms
     from the animation data in the output GLB). For each: share of mesh edges stretched beyond 1.6 times or
     compressed below 0.5 of their rest length; change of mesh volume in percent (for closed meshes); the worst
     5 vertices by distance from the average of their neighbours (spikes), in cm.
   - Cost: seconds and peak memory per mesh.
5. **Pictures** with Blender (Cycles, CPU), 1200x1200, neutral grey material, into `R/captures/w4-W9/<mesh>/`:
   `rest_front.png`, `rest_side.png` with the skeleton drawn as bones in front; `weights.png` with vertices
   coloured by their strongest joint (22 distinct colours); `walk.png`, `jump.png`, `attack.png` in the three
   poses above, front three-quarter view. Import the rigged GLB into Blender to make them (this also tests that
   a standard tool accepts the file: report any import warning).
6. **Report** `R/docs/wave4/reports/rigger.md`, with these headings exactly: `Verdict` (one of: usable as is /
   usable with limits / not usable; 6 lines of evidence), `How to run it`, `What the rigger is` (from step 1),
   `Test set` (table: mesh, source, licence, triangles, pose), `Results` (table: mesh, mode, time, each measure
   from step 4, pass or fail against the thresholds), `Where it breaks` (numbered, with the diagnostic text the
   rigger printed), `What a Rust port needs` (which files and functions the trial actually exercised, their line
   counts, and which outside libraries they called), `Licence notes` (the repository's LICENSE and NOTICE text as
   found, and the licences of the test meshes).

## Acceptance

- The driver reproduces the repository's own expected result on the synthetic fixture.
- At least 8 real-mesh runs from step 3 are attempted, each with a result row (success or refusal with reason).
- Every number in the report comes from a command you ran; the commands are in `How to run it`.
- No file in `R` outside your list changed; no browser, Electron or install script ran; nothing was installed
  outside `/data/kestrel-scratch/w4-W9/`.

You probably cannot view images: say so once, never describe how a picture looks. The orchestrator reviews them.

## Out of scope

Porting any code to Rust, changing the engine, hands with fingers, faces, animals, using Voxa3D, the rest of the
VoxaGame application.
