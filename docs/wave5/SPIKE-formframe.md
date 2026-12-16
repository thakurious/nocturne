# Spike — `sungkue/FormFrame` (Model + Auto-Rig + Motion + Cinematic War Cutscene)

## Purpose
Honest feasibility trial of [`sungkue/FormFrame`](https://github.com/sungkue/FormFrame) as an **optional offline CLI tool** (AGPL-3.0-or-later; generated assets/videos are AGPL-free; NEVER copy code into Nocturne or modify `/data/nocturne` source files!).

Evaluate whether FormFrame can genuinely deliver all three owner requirements out of the box:
1. **Proper rigged model:** create a convincing armored/equipped warrior humanoid (`make-model`), run `mesh-qa`, auto-rig with `rig`, verify valid `.glb` with skeleton & skin weights, and render an orthographic 3-view sheet (`start`).
2. **Real animation & motion:** animate combat motions (e.g. charge, sword swing, parry/clash) on the rigged warriors, render a `sheet` (key poses) and a `motion-sheet` (2×2 multi-angle trajectories), and check for rigging artifacts (shoulder/hip folding, detached parts, limb clipping).
3. **Cinematic war cutscene:** stage a short multi-actor, multi-shot battle cutscene (e.g. opposing warriors advancing and clashing with cinematic camera moves, dramatic lighting/atmosphere, sparks/trails/smoke VFX, stitched with `edit` + procedural battle `sound` if supported) into a playable `.mp4` plus 6 extracted keyframe PNGs for orchestrator visual inspection.

## Strict Workspace & Safety Rules
- Do ALL work strictly inside **`/data/nocturne-scratch/formframe-spike/`**.
- Do **NOT** modify ANY file inside `/data/nocturne/` or `/data/kestrel-range/` (W5-10b is running concurrently in `/data/nocturne`!).
- Do **NOT** copy any FormFrame source code into Nocturne.
- Use `nice -n 10` on all CPU/build commands.
- Use `--renderer cpu` by default (0% GPU contention with W5-10b!), or if testing `--renderer gpu`, wrap ONLY that command with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.

## Steps
1. **Clone & build FormFrame:**
   - `mkdir -p /data/nocturne-scratch/formframe-spike`
   - `git clone --depth 1 https://github.com/sungkue/FormFrame.git /data/nocturne-scratch/formframe-spike/repo`
   - `cd /data/nocturne-scratch/formframe-spike/repo && nice -n 10 cargo build --release --offline --locked`
   - Check binary works: `FORMFRAME=/data/nocturne-scratch/formframe-spike/repo/target/release/formframe`
   - Inspect built-in workflows/schemas: `$FORMFRAME tool index --json`, `$FORMFRAME tool template list --json`, `$FORMFRAME make-model spec` (and check `examples/` in the repo to use real idiomatic syntax!).
2. **Deliverable 1 — Rigged Warrior Model (`/data/nocturne-scratch/formframe-spike/out/model/`):**
   - Author a detailed humanoid warrior model (or two contrasting factions, e.g. knight/swordsman & spearman/raider with armor/helmet/cloak/weapon) using `make-model` (and `mesh-polish` if helpful).
   - Run `mesh-qa` and `rig` to produce `warrior_rigged.glb` (record triangle count, bone count, skin-weight stats, QA report, runtime).
   - Render a 3-view reference sheet (`start`) to `/data/nocturne-scratch/formframe-spike/out/model/warrior_3view.png`.
3. **Deliverable 2 — Animation & Motion QA (`/data/nocturne-scratch/formframe-spike/out/motion/`):**
   - Create/apply real combat animation clip(s) (charge/run + heavy sword slash + parry/impact) on the rigged warrior.
   - Render key-pose contact sheet (`sheet`) → `/data/nocturne-scratch/formframe-spike/out/motion/warrior_sheet.png`.
   - Render 2×2 multi-angle `motion-sheet` → `/data/nocturne-scratch/formframe-spike/out/motion/warrior_motion_sheet.png`.
4. **Deliverable 3 — Cinematic War Cutscene (`/data/nocturne-scratch/formframe-spike/out/war/`):**
   - Render at least **2–3 distinct cinematic shots** (e.g. Shot 1: wide low-angle battlefield march/charge of multiple warrior actors across dusty terrain under dramatic sky; Shot 2: dynamic close-up sword clash with `vfx_trails`, `vfx_particles`, `hitstops` / speed-ramp, handheld/orbit camera; Shot 3: dramatic hero follow-through/aftermath) at `960x540` (or `1280x720`) 24 fps, 2–3 s per shot.
   - Add procedural battle audio (`sound`) if available and stitch shots with `edit` (with transitions) into `/data/nocturne-scratch/formframe-spike/out/war/war_cutscene.mp4`.
   - Extract 6 representative PNG frames across the cutscene (2 per shot) using `ffmpeg` into `/data/nocturne-scratch/formframe-spike/out/war/frame_01.png` .. `frame_06.png` so the orchestrator can inspect every shot visually!
5. **Report (brutally honest):**
   - Build time, binary size, exact CLI timings for modeling, rigging, and each shot.
   - Real strengths AND real weaknesses/limitations observed (visual fidelity of procedural humans/armor, rigging quality/artifacts, ease of authoring multi-actor war scenes, whether `nocturne_asset` could load the exported `.glb`).
   - Exact file paths for `warrior_3view.png`, `warrior_sheet.png`, `warrior_motion_sheet.png`, `frame_01..06.png`, and `war_cutscene.mp4`.
