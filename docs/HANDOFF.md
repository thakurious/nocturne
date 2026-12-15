# Handoff: state at the end of wave 4 (15 Dec 2026)

Read this first when resuming. It says where everything is, what state it is in, and what happens next.
`R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d` (the workspace root; NOT a git repository).

## 1. What this project is

The owner's goal: a high-performance, scalable game engine that AI agents can use to build any kind of game, and
a first game on it that is as good as possible in graphics, physics, audio, navigation, terrain and gameplay.
Working names (never chosen by the owner, to be decided in the review): engine "Kiln", game "Kestrel Range".
Rust, wgpu 31, winit 0.30. Fidelity bar: high detail, grounded realism, nothing cartoonish or cardboard.
Target: 60 FPS at 1920x1200 on an Intel Arc 140V integrated GPU.

## 2. What happens next (do not skip)

**Wave 5 must not start.** The owner asked for an engine design review first. Agenda: `docs/ROADMAP.md`
section 14 (organisation of the code, a name, capabilities when fully built, specialities, how to get the best
performance with high-quality graphics). Open the next session by preparing a written proposal for that review
and asking the owner the open questions (section 6 below). Do not launch agents for wave 5 work before it.
**15 Dec, second session:** the proposal is written: `docs/ENGINE_REVIEW.md` (decisions D1 to D14 in its
section 0). It also records a finding: the bench serialises CPU and GPU (`wait_idle` every frame), so the wave-4
"56 FPS" may understate the real, pipelined game. Owner's answers go into that file before wave 5 starts.

## 3. Where everything is

| What | Where |
|---|---|
| Workspace root | `R` |
| Engine crates | `R/crates/kiln_core` (1,014 lines of Rust), `kiln_physics` (5,196), `kiln_audio` (8,283), `kiln_procgen` (14,392), `kiln_ai` (6,389), `kiln_asset` (4,223), `kiln_render` (17,173 + 5,502 of WGSL shaders in `src/shaders/`), `kiln_trace` (1,490; CPU ray tracing and light probes), `kiln_fluid` (2,116; CPU liquid solver) |
| Engine tools and samples | `R/crates/kiln_lab` (render lab: captures, benches), `R/crates/kiln_samples` (runnable samples behind the documentation) |
| Game crates | `R/crates/kestrel` (the binary, 9,654), `kestrel_proto` (frozen contract), `kestrel_sim`, `kestrel_enemies`, `kestrel_present`, `kestrel_sound` |
| Assets (182 MB) | `R/assets/weapons/` (rifle `vx9_next`, attachments, pistol), `R/assets/props/` (11 Poly Haven scans), `R/assets/plants/` (7 generated plants), `R/assets/kestrel-icon.png` |
| Scripts | `R/tools/launch-kestrel.sh` (launcher), `fetch_polyhaven.py`, `treegen_export.mjs`, `check_docs.py`, `rigger_trial/` |
| Agent entry point | `R/AGENTS.md` (rules, crate table, how to check work without a screen), `R/CLAUDE.md` |
| Documents | `R/docs/ROADMAP.md` (plan, tool surveys, test-map layout, review agenda), `R/docs/WAVE4.md` (this wave: rules, status board, lighting log, close-out in section 8), `R/docs/wave4/*.md` (every task specification), `R/docs/wave4/reports/*.md` (earshot, props, treegen, rigger), `R/docs/ENGINE_GUIDE.md`, `R/docs/ARCHITECTURE.md`, `R/docs/guide-notes/` (per-task notes on the guide library), `R/docs/modelling-framework/` |
| Review pictures (1.8 GB) | `R/captures/` (`w4-W1` ... `w4-W11` per task) |
| Build output | `R/target/` (the game binary is `R/target/release/kestrel`); GPU lock file `R/target/gpu.lock` |
| Scratch (9 GB) | `/data/kestrel-scratch/` (`w4-*` per task, `w4-check/` my review sheets, `launch/` game logs) |
| **Backups** (the only undo) | `/data/kestrel-scratch/backups/wave4-closed-2026-12-15.tar` (all sources, assets and documents at this handoff) and `pre-wave4-2026-12-15.tar` |
| Guide library (read-only) | `/data/blueprintbin/library`; local additions in `/data/blueprintbin/local/` |
| Launcher entry | `~/.local/share/applications/kestrel-range.desktop` |
| Memory for the assistant | `~/.claude/projects/-home-saurabh--t3-scratch-2026-12-14-in-data-blueprint-we-have-a3c4e03d/memory/` |
| Off limits | `/data/stealth-game`, `/data/stealth-game-characters`, `/data/jungle-test`, `/data/gamedev` (only the gun models and tool binaries already used were allowed) |

## 4. State of the build

- `nice -n 10 cargo build --release --workspace --all-targets` succeeds.
- 275 tests pass across `kiln_render` (87 + 7 + 5 + 31), `kiln_trace` (15), `kestrel` (96), `kiln_lab`,
  `kestrel_present`; the other crates passed when last run in this wave.
- `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot` exits 0.
- `python3 -I tools/check_docs.py` passes (the documents predate water, bounce light, foliage, props and
  `kiln_trace`: they need a refresh).
- Frame rate, quiet machine, full game, 1920x1200 High: 56 FPS with dynamic resolution off (frame 17.9 ms,
  GPU 15.5 ms), 60.9 FPS with it on. The 60 FPS target at native resolution is currently missed.
- No agents are running. No background processes were left.

## 5. What wave 4 delivered and what it left

Full table: `docs/WAVE4.md` section 8. In short: water (sea, pond, reservoir in the level, scene reflections);
the sky brightness bug fixed at its source and lighting refitted; bounce light from probes in the game;
the newer rifle with moving parts, visible reload and a holographic sight; scanned props with detail levels
(barrels and rocks in the level); a proven plant source with cut-out leaves and wind; sounds from files and
earshot's verdicts; a CPU fluid solver; engine documentation with a checker; the launcher entry.

Not done, carried forward: reflections on metal and wet ground; night pass; lighting test suite and reference
path tracer; one GPU sky map shared by ambient and reflections; effects polish; the four plain weapons and a
machine; crates (the scans do not fit); GPU fluid; Effekseer comparison; crest foam repeats on rough seas;
documentation refresh; hero textures have one size (props stored at 2048 px: +67 MB, about 4 s start-up).

## 6. Open questions for the owner

1. The engine review itself (section 2).
2. Recorded sound samples from a CC0 library, or keep everything synthesised?
3. Colab for model generation and for comparing a neural rigger: how is it driven, where do input images come
   from, what credit budget?
4. Multiplayer model: co-operative with one authoritative host, or competitive?
5. Does the gun feel right now (bob speed, the sight's eye distance of 0.28 m)?
6. GPU fluid now or later; Effekseer or our own effects.
7. Which small game should a fresh agent build as the acceptance test (driving or exploration)?

## 7. Rules that still hold

- Subagents run ONLY on `opencode-go/deepseek-v4.1-flash` (label "DeepSeek V4.1 Flash 1214", provider
  `opencode`). It probably cannot view images: write a full specification per task with numeric acceptance
  criteria (pattern: `docs/wave4/*.md`), and review every picture yourself.
- Lighting is the orchestrator's own work, not delegated.
- The owner works on this laptop: `nice -n 10` on everything, cargo capped at 3 jobs, at most 3 to 4 agents at
  once, every GPU program under `flock R/target/gpu.lock`, benchmarks 4 s or less.
- Compare performance only with the alternating `--ab key=value` bench; separate runs drift by up to 1 ms.
- No accounts, paid services or logins without the owner's decision; never put the owner's details in requests.
- Not a git repository: never delete or reset; take a tar backup before any risky step.

## 8. Useful commands

```
nice -n 10 cargo build --release --workspace --all-targets
flock target/gpu.lock nice -n 10 cargo test --release -p kiln_render
nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot
flock target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --capture spawn,yard,reservoir --out /data/kestrel-scratch/w4-check/x --size 1280x800 --time-of-day 13
flock target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --bench --seconds 4 --drs off --ab gi=0
flock target/gpu.lock nice -n 10 cargo run --release -p kiln_lab -- --scene water --capture sea_horizon --converge 16 --out /data/kestrel-scratch/w4-check/x
flock target/gpu.lock nice -n 10 cargo run --release -p kiln_render --example sky_measure
tools/launch-kestrel.sh            # play (what the launcher entry runs)
```
Switches for comparison: `--set gi=0..3` (bounce light), `--set ssr=0..3` (water reflections), `--set props=0|1`.

## Owner's answers, 15 Dec (third session)

Recorded in `docs/ENGINE_REVIEW.md` ("Owner's answers"): engine name Nocturne (name check still to do), game stays
Kestrel Range (demo only), upscaled High accepted, 3D only, platforms Linux + Windows + macOS, Colab wanted (tools
copied to `/data/shared-tools/colab`, sign-in not copied), effects compared against a reference. Still open: D1, D2,
D6, D9, D11, D12, D14. Wave 5 has not started.
