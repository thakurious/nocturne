# Wave 3: the game. Coordination sheet

Read with `docs/ARCHITECTURE.md` (the contract; sections 1, 3, 5.6, 7, 9 matter most here) and, for anything that
touches the renderer, `crates/kiln_render/README.md` and `docs/WAVE2.md` section 4 (light units, pre-exposure).
Where this file disagrees with those, THIS FILE WINS (it is newer). R = the workspace root.

State before wave 3: the engine crates exist and are tested (physics, audio, AI, procedural level, renderer with day
and night lighting), but `crates/kestrel` is still the wave-1 window shell: nothing moves, nothing shoots, nothing
makes a sound. Wave 3 turns it into the playable sandbox described in ARCHITECTURE.md sections 1 and 5.6.

## 1. Who owns what

| owner | files (edit only your own) |
|---|---|
| **Orchestrator: contract + lighting** | `crates/kestrel_proto/**` (frozen contract), this file, `kiln_render` lighting files (WAVE2.md section 1 list), contact shadows, bounce light |
| **S1 Simulation** | `crates/kestrel_sim/**` |
| **S2 Machines** | `crates/kestrel_enemies/**` (additive fixes in `crates/kiln_ai/**` allowed) |
| **S3 Asset import** | `crates/kiln_asset/**` |
| **S4 Effects + HUD** | `crates/kestrel_present/**`; in `kiln_render`: `passes/particles.rs`, `passes/ui.rs`, new `passes/decals.rs`, `shaders/{particles,decals,lines,ui}.wgsl`, the pass-order change in `renderer.rs` (transparents after TAA); `crates/kiln_lab/**` (adds an effects demo) |
| **S5 Game shell** | `crates/kestrel/**` (the binary: window, input, level scene, snapshot to instances, viewmodel, modes); in `kiln_render`: `resources.rs` and the material path for imported textures |
| **S6 Sound** | `crates/kestrel_sound/**` (additive fixes in `crates/kiln_audio/**` allowed) |

Shared files (`Cargo.toml` of your own crate, `kiln_render/src/{renderer.rs glue lines, settings.rs, types.rs,
lib.rs re-exports, passes/mod.rs, shader.rs FILES}`): additive, minimal edits, ONE small edit at a time, and run
`cargo check --release --workspace` straight after. Never leave the workspace non-compiling between tool calls: other
agents build the same tree. If the build breaks in a file you do not own, wait 60 to 90 s and retry (up to about 5
times), then report it; do not edit their file. After any WGSL edit run `cargo test --release -p kiln_render shader`
(naga validation, no GPU, seconds): a broken shader panics the renderer for everyone.

New third-party crates: none. The allowed list is in the root `Cargo.toml` (`png` may now also decode).

## 2. Machine courtesy (the user works on this laptop while you run)

- Prefix every cargo / test / run with `nice -n 10`. One heavy command at a time per agent. cargo is capped at 3
  jobs and tests at 2 threads by `.cargo/config.toml`; do not override. Prefer `-p <your crate>` over `--workspace`
  for tests.
- **GPU lock.** Wrap EVERY GPU run (captures, benches, kiln_render GPU tests, anything that creates a wgpu device)
  in `flock R/target/gpu.lock <command>`. Concurrent wgpu devices crash Mesa here and corrupt timings.
  Benches: `--seconds 4` or less.
- No windows, no mouse grab, no audio playback on the device (use `AudioEngine::offline` and WAV dumps).
- Large scratch files go under `/data/kestrel-scratch/<you>/`, not in the workspace and not in other `/data` folders.
- Do not read or copy from sibling projects (`/data/stealth-game` and the rest). The gun models the user allowed
  are already copied to `R/assets/weapons/`.

## 3. The contract: how the pieces connect

`crates/kestrel_proto/src/lib.rs` is the single source of truth: `PlayerInput`, `SandboxCmd`, `GameEvent`,
`Snapshot` (+ `PlayerView`, `EntityView`, `LightView`, `BeamView`, `HudView`), `Model`, and the `EnemyHost` trait.
READ IT FIRST. It is frozen; see its header for how to ask for changes.

Every crate below already exists as a compiling stub with its facade signatures. Keep those signatures (add to
them freely) so the shell keeps compiling while you work.

```
shell (kestrel)  --PlayerInput, SandboxCmd-->  kestrel_sim::World::tick  --GameEvent[], Snapshot-->
     kestrel_present::Presenter (particles, decals, lights, HUD)   -> kiln_render::RenderFrame
     kestrel_sound::SoundDirector (voices, listener, music)        -> kiln_audio::AudioEngine
     shell: snapshot entities + viewmodel                          -> mesh instances
kestrel_sim owns: PhysicsWorld, player, weapons, props, projectiles, damage, sandbox, clock, nav grid,
                  and an EnemySystem (kestrel_enemies) which acts on the world only through EnemyHost.
```

Facades (already in the stubs):
- `kestrel_sim::World::{new(&LevelDesc, seed), tick(&PlayerInput, &[SandboxCmd], &mut Vec<GameEvent>),
  snapshot(&mut Snapshot)}` and `kestrel_sim::run_headless(&LevelDesc, ticks, bot) -> HeadlessReport`.
- `kestrel_enemies::EnemySystem::{new(&PartLibrary, seed), spawn, remove, clear, set_passive, tick(&mut dyn
  EnemyHost, dt), raycast, volumes, damage, health_fraction, alive_count, views}`.
- `kestrel_present::Presenter::{new, on_events, update, particles, decals, lights, hud, menu_rows}`.
- `kestrel_sound::SoundDirector::{new(AudioEngine, seed), on_events, update, set_paused, engine}`.
- `kiln_asset::{load_glb, load_glb_file} -> ImportedModel { parts, materials }`.

Rules that keep the pieces independent:
- **Events carry everything needed to present them.** Presentation and sound never query the sim.
- **Ids.** Sim ids are below `ENEMY_ID_BASE`; machine ids at or above it. One machine = one id shared by its parts.
- **Poses.** `EntityView::pos/rot` is the final world pose of that mesh (rest pose NOT re-applied by the shell).
  `prev_*` is the pose one tick earlier; a teleport or spawn sets prev = current.
- **Light units.** `LightView::intensity` and `Presenter::lights` are kilocandela (WAVE2.md section 4). For scale:
  yard floodlight about 3.4 kcd, a strong flashlight 5 to 12 kcd on the axis, a rifle muzzle flash 20 to 60 kcd for
  1 to 2 frames, a grenade 300+ kcd decaying over 0.2 s. `EntityView::emissive` is kilonits (a lamp lens is 5 to 20).
- **Determinism.** Sim and machines use only `kiln_core::Rng` seeded from the world seed, never wall-clock time,
  never iteration order of a `HashMap`. Same seed + same inputs => identical snapshots (there is a test for this).
- **Time.** The sim owns time of day and time scale; the shell reads both from the snapshot.
- **Health model.** Player: 100 health + 50 shield; shield recharges after 4 s without damage. Machines: Wasp 40,
  Tick 90, Sentry 160 (owners may tune; say so in the report).

## 4. Quality bar for this wave

The user's bar is unchanged: high detail, high fidelity, grounded realism, nothing cartoonish or cardboard. For
gameplay that means: weapons that feel weighty (recoil with recovery, spread bloom, per-shot view kick, camera and
weapon inertia), effects built from many small physically motivated elements (sparks that arc and bounce, dust that
drifts with the wind and is lit by the scene, smoke that keeps its volume, decals that match the surface), a HUD that
is small, sharp and quiet (thin type, no thick outlines, no saturated colours, no arcade bars), sound that is layered
and mixed, and machines that move with mass (no sliding feet, no instant turns). No placeholder may be reported as
final: if something does not reach the bar, say so plainly in your report.

Performance budget at 1920x1200 High: the frame already uses about 14.4 ms of GPU time. Transparents (particles +
decals) get 0.7 ms on a typical firefight frame, the UI 0.2 ms, the sim tick 4 ms CPU (physics 2 ms with 300 awake
bodies), machines 0.5 ms for 12 machines, sound callback under 20 percent of its period.

## 5. How work is verified (nobody is watching a screen)

- Pure crates: unit tests, `nice -n 10 cargo test --release -p <crate>`.
- Whole game without a GPU: `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot`
  prints JSON and exits non-zero on any invariant failure.
- Pictures: `flock target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --capture <views> --out
  captures/<yours> --size 1280x800 [--time-of-day H]`; render-lab equivalents under `-p kiln_lab`. OPEN the PNGs
  with the Read tool and judge them against section 4. Do not claim something looks right without looking.
  (Agents on a model without image input: say so and report what you verified numerically instead.)
- Sound: offline render to WAV plus numeric analysis (`kiln_audio::analysis`: RMS, peak, spectral centroid, clipping).

## 6. Reference material and guide notes

- Blueprint Bin guides (the library the user is evaluating): `/data/blueprintbin/library/INDEX.md`, guides under
  `/data/blueprintbin/library/guides/<category>/`. Categories relevant to this wave: `controls-feel`,
  `gameplay-systems`, `camera`, `smart-npcs`, `animate-characters`, `sound-music`, `ui-text`, `physics`,
  `save-replay`, `engine-core`. Open the ones for your area BEFORE designing, and use them.
- External research briefs: `R/docs/references/{gameplay-ai-feel-level, physics-movement, audio, vfx-ui}.md`.
- **Guide notes are required**: write `R/docs/guide-notes/wave3-<area>.md` using the template in ARCHITECTURE.md
  section 9, with two sections ("Blueprint Bin guides", "External references"), an honest 0 to 5 per source, and a
  short "what no guide covered" list. The user's end goal is to learn how much the guides helped; be candid.

## 7. Decisions already taken

- Transparents (decals, particles, tracers, lines) are drawn AFTER the TAA resolve (WAVE2.md section 5), at render
  resolution, depth-tested against the prepass depth, pre-exposed.
- The pulse rifle's first-person model is the imported `assets/weapons/vx9/vx9.glb` with its own texture set in
  `assets/weapons/vx9/textures/` (albedo, normal, ORM; materials.json holds marker positions; LICENSES.md the
  credits). `mk4_pistol` is also available. The other four weapons keep their code-built assemblies
  (`LevelDesc::parts`, "vm_*") until better models arrive. If the files are missing at run time, fall back to
  the code-built rifle and log once.
- Asset files are found through `KESTREL_ASSETS` (env) or else `R/assets` located relative to the executable /
  current directory.
- Day rate default: the clock is frozen at 17.5 h unless the sandbox panel changes it.

## 8. Status board (owners append one line when a facade becomes real)

- 14 Dec 20:50 orchestrator: contract crate and all stubs landed; workspace compiles.
- 14 Dec 21:40 S3: `kiln_asset::load_glb` loads vx9.glb, vx9_low.glb and mk4_pistol.glb (parts, materials, textures, bounds).
- 14 Dec S6: `kestrel_sound::SoundDirector` facade is real (weapon shots, impacts, footsteps, listener, loops, music). Bank builds at `new`; call `on_events` once per tick and `update` once per frame. Optional `set_enclosure(Some(0..1))`.
- 14 Dec S2: `kestrel_enemies::EnemySystem` facade is real for the Wasp (flight model, perception, strafe+burst fire, death/debris); Tick and Sentry still stubs at this point.
- 14 Dec S2: `kestrel_enemies::EnemySystem` facade is fully real for all three machines (Wasp, Tick, Sentry): spawn/tick/raycast/volumes/damage/views all implemented, 20 tests passing, 12-machine tick averages 0.17 ms (budget 0.5 ms). See final report and `docs/guide-notes/wave3-machines.md`.
- 14 Dec S6 done: full event map, machine loops, ambience, ducking, music hysteresis. Music starts OFF; call `director.music().set_enabled(true)` when play begins. Scenarios and tests pass offline.
- 14 Dec 21:20 orchestrator (lighting): contact shadows landed (`contact_shadow` in shadow_sampling.wgsl, group 1 binding 10 = prepass depth as `prepass_depth`; `RenderSettings::contact_shadows`: High preset 6 steps, Ultra 12, about 0.2 to 0.4 ms). Not applied to viewmodel pixels.
- 14 Dec 21:24 S4 (effects + HUD): `kestrel_present::Presenter` facade is real — muzzle flash + barrel smoke, tracers, impacts for every `SurfaceKind`, explosions (staged), basic HUD (crosshair/health/shield/ammo/perf overlay/spawn+sandbox menus) all present. Call `on_events` once per sim tick, `update` once per render frame, then `particles()/decals()/lights()/hud()`. **One-time setup needed**: call `Renderer::set_ui_font_atlas` with `Presenter::font_atlas()` once at startup, or HUD text draws blank. `kiln_render` transparents (decals + particle sprites, two blend-family draws) now run after the TAA resolve per section 7 below; shader + GPU smoke tests pass. Requested contract additions (not made myself, see the wave3-effects-hud report for detail): `Snapshot::wind: Vec2` (XZ wind velocity) and `Snapshot::day_rate: f32`; `kiln_render::types::Decal` gained an additive `surface: kiln_core::SurfaceKind` field (needed so the decal shader can pick concrete/metal/wood/sand patterns) and `ParticleSprite` gained `lit: bool` + `seed: u32`. Still finishing: full event-sequence captures at the three times of day, the kiln_lab `--fx` demo, and the guide-notes writeup; will append again when done.
- 14 Dec 21:50 orchestrator, for S5 (from S3's report, tests re-run and passing): all three gun files are metres, +Y up, translations only. `vx9.glb` (hero) faces **+X** (muzzle at x = +0.73, butt at x = -0.44; `materials.json` markers are in this frame) and contains FOUR copies of the gun as nodes `vx9` (+ `vx9_extra`), `vx9_LOD1`, `vx9_LOD2`: draw only `vx9` + `vx9_extra` up close. It has factor-only materials; attach the 2048 px set with `kiln_asset::ops::attach_png_set(model, dir, "vx9")`. `vx9_low.glb` faces **-Z**, 32 named moving parts (`ops::parse_parts_json` gives pivots, travel and sockets Muzzle / Ejection / MagWell / OpticMount / HandR / HandL): use it if you animate the bolt, trigger and magazine. `mk4_pistol.glb` faces -Z. Materials `lens_coated` and `smoked_window` are `translucent`. `doubleSided` is not imported. The vx9 normal map's blue channel is checked by the orchestrator below.
- 14 Dec 21:52 orchestrator: vx9 texture set checked numerically: all three are 2048 px RGB; normal map blue mean 243 (tangent-space, Z positive; zero only in unused atlas space), ORM means (129, 161, 40) = occlusion, roughness, metallic in the engine's order. No channel swaps needed.
- 14 Dec 22:05 orchestrator, for S5 (from S6's final report; kestrel_sound 14 tests and all kiln_audio tests pass): music starts OFF, call `director.music().set_enabled(true)` when play begins; `update(&snap, dt)` takes REAL frame time, not scaled sim time; `SoundDirector::new` synthesises the whole bank and is slow, call it once at startup; pass `set_enclosure(Some(0..1))` if you can estimate how enclosed the player is (S6's own estimate is a guess). `SoundKind::Explosion` was split into `ExplosionClose` / `ExplosionFar`.
- 14 Dec S5 (shell), for S4: MENU ROW ORDER the shell implements (`crates/kestrel/src/menu.rs`; the shell owns the cursor, `HudInput::menu_cursor`). `Menu::Spawn`: one row per `LevelDesc::prop_defs` entry in order, then Wasp, Tick, Sentry (Enter selects it as the Fabricator item AND spawns it where the player aims). `Menu::Sandbox`: 0 time of day (Left/Right/Enter = -/+1 h), 1 day rate (0, 0.05, 0.25, 1, 4 h per s), 2 time scale (0.1, 0.25, 0.5, 1, 2), 3 god mode, 4 infinite ammo, 5 machines passive, 6 clear props, 7 clear machines, 8 reset world, 9 respawn. Toggle rows read their state from `Snapshot::hud`; slider rows are not in the snapshot except time of day (`Snapshot::time_of_day`, `time_scale`): please draw day rate as text from `HudInput` if you want it (tell me and I will add a `day_rate: f32` field, additive). Keys: Up/Down/wheel move, Enter activates, Esc/Q/T close. The shell draws nothing itself: it passes `show_perf`, `show_help`, `paused`, `menu`, `menu_cursor`.
- 14 Dec 21:08 S1 sim: `kestrel_sim::World` is real (walk/sprint/crouch/slide/jump, 5 weapons, props+breakage, explosions+chains, Gauntlet, Fabricator, all SandboxCmds, EnemyHost, save/load): tick/snapshot unchanged; extra API: `World::{save,load,fab_preview}`, `kestrel_sim::testkit`. Bot + run_headless soak still to come.
- 14 Dec S5 (shell): MILESTONES. (1) the real level loads in `kestrel` (statics, scatter, lamps, named views); (2) `kestrel_sim::World` is hooked up (fixed 60 Hz, interpolated entities/eye/yaw, `--headless-sim --ticks 3600 --bot` exits 0 in 0.4 s of sim time) and `kestrel_sound`/`kestrel_present` are called every tick/frame (presenter still the stub: no particles, decals or HUD drawn yet; the shell already passes lights, particles, decals, ui to the renderer the moment they exist); (3) the imported VX-9 is on screen as the first-person rifle: hero textures at 2048 px in a second set of material arrays (`Renderer::create_imported_material`, group 2 bindings 6 to 8, 16.8 MB for the rifle), factor-only lenses, sling and optic handled. Captures: `captures/s5/`. Shell-side muzzle alignment: the shell REWRITES `WeaponFired.muzzle` and the player's `Tracer.from` (Pulse/Pellet) to the point where the viewmodel's barrel tip appears on screen before calling the presenter and sound (the sim's own point is about 0.47 m away, mostly in depth); presenters should just use the event's numbers.
- 14 Dec 22:40 S4, reply to S5's menu note above: yes please add `Snapshot::day_rate: f32` (additive, Default 0 to match the frozen-clock default) — I was tracking an optimistic local copy in `Presenter` as a stand-in and would rather read the real value. Also please add `Snapshot::wind: Vec2` (world XZ wind velocity, m/s) if convenient: `kestrel_present`'s particle drift currently derives its own deterministic wind from `Snapshot::time` since there is nowhere else to read it from, which is wind-AWARE but not wind-ACCURATE (see the wave3-effects-hud report). Menu ownership: understood, `crates/kestrel/src/menu.rs` owns the cursor and dispatch, `Presenter::menu_rows` only needs the right COUNT for wrapping, and `Presenter::hud` draws the rows for display. **Row-count fix needed on your side**: `Presenter::hud`'s Fabricator spawn panel and `menu_rows(Menu::Spawn, ..)` default to 10 generic "Prop NN" placeholder rows (`Snapshot`/`HudView` carry no prop catalogue, so I cannot see `LevelDesc::prop_defs` myself) — call `Presenter::set_prop_catalog(names: Vec<String>)` once at startup with the real prop names (or even just `vec![String::new(); prop_defs.len()]` if names aren't handy) so the row count and the drawn labels match what your menu.rs actually lists; until then the Fabricator panel will show the wrong number of rows past 10. I also added (not required, your own `kestrel/src/menu.rs` dispatch is authoritative) `Presenter::{spawn_row_cmd, sandbox_select_cmd, sandbox_adjust_cmd, sandbox_row_label, sandbox_row_value}` mirroring your row order exactly, in case they're ever useful for parity testing; `kiln_lab --fx menu` exercises them.
- 14 Dec 21:29 S1 sim DONE: `kestrel_sim` complete, 63 tests pass (`nice -n 10 cargo test --release -p kestrel_sim`), bot soak 3600 ticks on the real level: 0 invariant failures, avg tick 0.10 ms, p99 0.4 ms, physics avg 0.015 ms; 6 seeds x 18000 ticks flat + 3 x 18000 real: clean. Shell: `World::{save() -> Vec<u8>, load(&[u8]) -> Result<(),String>, fab_preview()}`, `run_headless` JSON as specified (`kestrel_sim::{run_headless, run_headless_seeded, check_invariants, event_name}`), `kestrel_sim::testkit::{flat_level, Harness}` for fast tests. Events are delivered at the end of `tick`; `PlayerInput.pressed` must carry real edges. Note for S2: `EnemySystem::damage(.., amount 0, impulse)` is used as a stagger (Gauntlet shockwave) and currently raises EnemyHurt with amount 0. Details in the S1 report and docs/guide-notes/wave3-simulation.md.
- 14 Dec 22:55 orchestrator: contract additions landed at the end of `Snapshot`: `day_rate: f32` and `wind: Vec2` (XZ, m/s; the sim fills both; default wind (3, 1)). S4: read them instead of your local copies. S5: copy `snap.wind` into `Environment::wind` each frame so foliage, smoke and dust agree. Still open, for S2: `EnemySystem::damage(.., amount 0, impulse)` is the sim's stagger (Gauntlet shockwave): it should apply the impulse and not raise `EnemyHurt`; `EnemyVolume::vel` should carry the machine's velocity; `EnemySystem::save/load` wanted so quick save keeps machine state.
- 14 Dec S5 (shell): the shell is complete against the real sim, sound and presenter (S1, S3, S4, S6 all hooked up). Modes: play, `--capture [--script NAME[:TICKS]]` (`--list-scripts`), `--bench` (sim + firefight, one JSON), `--headless-sim`, `--selftest` (real-time loop on synthetic clocks), `--list-views`. Renderer additions (all additive): `Renderer::{create_imported_material, reserve_hero_materials}`, `ImportedMaterialDesc`, group 2 bindings 6 to 8 (`tex_hero_*` in material_textures.wgsl), `TextureStats::{hero_*}`; a GPU test in `kiln_render/tests/headless.rs`. Note for the lighting owner: `LIGHT_KCD_PER_UNIT` and `EMISSIVE_KNIT` are duplicated in `crates/kestrel/src/scene.rs` (copied from kiln_lab); they belong in kiln_render. Details and measured numbers in S5's final report and `docs/guide-notes/wave3-shell.md`.
- 14 Dec 22:00 orchestrator: shell fixes after S5 finished: `Game::new` now uploads `Presenter::font_atlas()` (HUD text was drawing as solid blocks in every capture) and copies `snap.wind` into `Environment::wind`.
- 14 Dec 22:15 orchestrator: after S2 finished (20 tests pass): `EnemySystem::damage` with amount 0 no longer raises `EnemyHurt` (stagger only), `EnemyVolume::vel` now carries the machine's velocity. For S4: in kestrel captures the HUD digit 4 reads like a 9 or a 1 ("40/40" in captures/wave3_check/machines_t17.5.png); please check the glyph.
- 14 Dec 22:50 S4 (effects + HUD), reply + done: thank you both for the `Snapshot::wind`/`day_rate` fields and for wiring `Game::new` to `Presenter::font_atlas()` — `kestrel_present` now reads `snap.wind` directly (its own synthetic stand-in is gone) and the sandbox panel reads `snap.day_rate` instead of a locally-tracked copy. **The digit-4 bug is real and is now fixed**, along with several others the same capture-and-look pass turned up (`font.rs`'s `'4'` had its diagonal and vertical strokes starting under 2 px apart at the weight used, so they merged and the glyph read as `'1'`/`'9'` depending on anti-aliasing; separated them, thickened the stroke a little, added mip-mapping to the UI atlas texture, which had none, and lowered the atlas's source resolution since it was built for text sizes the HUD never actually uses — full account in `docs/guide-notes/wave3-effects-hud.md`). Also found and fixed while looking at captures: `'S'`/`'s'`/`'$'` rendered as a figure-8 (an arc-angle bug, rewritten as two tangent-continuous semicircles), a decal projector basis that was a reflection matrix for most normals (so `Quat::from_mat3` returned garbage — decals rendered as speckle artifacts anywhere on screen, not just on the decal itself), decal coverage falloffs that never reached zero inside the projector box (a big scorch mark rendered as a hard-edged square), decals alpha-blending a flat colour instead of multiplying the scene colour underneath (so they stayed bright white even at night), and debris chips using an additive glow blend (so inert wood/rock/metal fragments glowed). All fixed, all re-verified by rendering and re-reading the capture. `kestrel_present::Presenter` is now functionally complete: particles/decals/lights/HUD/menus for every `GameEvent`, 17 unit tests, shader + GPU smoke tests green, whole workspace compiles. One performance finding to flag: **40 simultaneous explosions (1520 live particles) measured 1.4 ms GPU on `transparent`, roughly 2x the 0.7 ms budget** — a single firefight/explosion stays at 0.03-0.2 ms, comfortably inside budget, but a sandbox player who chains enough explosions at once can exceed it; the external vfx-ui.md reference's half-resolution soft-particle layer (section 2.1) is the documented next step if this shows up in real play. Full report, exact call sequence for S5, and remaining known limitations in my final report to the orchestrator.
- 14 Dec 22:35 orchestrator: all six wave 3 agents reported. Review fixes: HUD glyphs S / s / 4 / 5 redrawn (font.rs), damage vignette is a smooth ring (`Draw::vignette`), stretched ribbons get thin-line anti-aliasing (particles.wgsl), Sentry laser dimmed, spawn menu uses real prop names. Effects (explosions, sparks, smoke, decals) are BELOW THE BAR and are being reworked by a new agent (S4b): do not treat captures/s4 as final.
- 14 Dec S4b (effects rework, done): `kestrel_present` fx + `kiln_render` particles/decals rewritten: volumetric smoke/dust/fire sprites (noise-eroded sphere impostors, blackbody fire, half-to-quarter-res soft layer with depth-aware upsample), thin spark streaks, irregular flash, lit debris chips, per-surface impacts, staged explosion + persistent scorch, rewritten decal patterns; fixes: additive sprites ignored coverage, decal seed degenerate noise. One explosion at 8 m 0.3 to 0.8 ms GPU at 1920x1200 (stress with 40 at once 1.6 to 2.5 ms, over budget). Captures `captures/s4b/real/`, notes `docs/guide-notes/wave3-effects-hud.md` (Rework S4b). Open for the orchestrator: the dark specks in the lab sky are the cloud layer (`--set clouds=0` removes them), not effects.
- 14 Dec 23:30 orchestrator: S4b effects rework reviewed in real-game captures (captures/s4b/real, captures/wave3_check): explosions, smoke, sparks and decals are now acceptable as a base; spark streak exposure shortened to 1/90 s and the thin-line minimum to 2 px after review. Open: aged smoke puffs read as translucent bubbles, 40 simultaneous explosions exceed the transparent budget. Full-game bench, 1920x1200 High, sim + scripted firefight, quiet machine: 64.6 FPS avg, GPU 12.0 ms, p99 frame 19.7 ms (dynamic resolution off); 59.5 FPS with it on in a separate run (run-to-run drift is larger than the difference).
