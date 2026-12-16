# W6-8: Fresh-Agent Outside-Game Acceptance Test ("Ironridge Bastion")

- **Engine repo (READ-ONLY — DO NOT MODIFY ANY FILE IN `/data/nocturne`!):** `/data/nocturne`
- **Outside game workspace (create here):** `/data/nocturne-scratch/w6-8-outside-game/`
- **Allowed documentation to read first:**
  1. `/data/nocturne/docs/ENGINE_GUIDE.md`
  2. `/data/nocturne/docs/SHADER_SKILL.md`
  3. Public crate `README.md` files under `/data/nocturne/crates/*/README.md` (if needed for exact method signatures, note any missing signatures in `FRICTION_REPORT.md`!).
- **Strict Dependency Rule:** Your `Cargo.toml` at `/data/nocturne-scratch/w6-8-outside-game/Cargo.toml` may depend ONLY on:
  - `nocturne = { path = "/data/nocturne/crates/nocturne" }`
  - `png = "0.18"` (for saving PNG captures if desired)
  Do NOT add direct path dependencies on `nocturne_render`, `nocturne_physics`, etc. — use ONLY what `nocturne` re-exports (`nocturne::prelude::*`, `nocturne::render`, `nocturne::physics`, `nocturne::procgen`, `nocturne::cloth`, `nocturne::fracture`, `nocturne::vehicle`, `nocturne::audio`, `nocturne::gameplay`, `nocturne::world`, `nocturne::core`, `nocturne::glam`).
- **Rules:** `0` compiler warnings, `0` `unsafe`, `0` wgpu validation errors, deterministic, `nice -n 10` on all commands, wrap EVERY GPU run with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.

---

## 1. Purpose

Prove that **Nocturne** (after Wave 6) is a genuinely self-contained, general-purpose 3D game engine that an independent game project outside `/data/nocturne` can build on using **only the public `nocturne` facade crate** — and surface any honest API or documentation friction in `FRICTION_REPORT.md`.

---

## 2. Game Vertical Slice to Build ("Ironridge Bastion")

Build a standalone binary crate at `/data/nocturne-scratch/w6-8-outside-game/` implementing `nocturne::Game` and integrating **at least 6 Wave 5/6 engine subsystems together in one cohesive scene**:

1. **Procedural Settlement & Hinged Doors (`nocturne::procgen` + `nocturne::physics`):**
   - Generate a small terrain-conforming courtyard settlement (`SettlementSpec` / `generate_settlement`) with procedural PBR materials (`nocturne::procgen::texgen::materials`: stone, plaster, timber, roof, cobbles, iron, fabric) and mount at least one `DoorSpec` in `PhysicsWorld` with `JointDesc::Revolute` so the door physically swings open.
2. **Dynamic Weather & Shelter Exclusion (`nocturne::world::environment` + `nocturne::render`):**
   - Drive `EnvironmentController` in a rainy/stormy autumn or dusk climate, feeding `Renderer::{set_weather, set_season_tint, set_shelter_boxes, stamp_ground_track}` directly from the settlement's `shelter_boxes` so cobblestones glisten with rain puddles outside while the cottage interior stays 100% warm and dry.
3. **Wind-Driven Hybrid Cloth (`nocturne::cloth`):**
   - Hang at least one fluttering cloth banner (`ClothBackend::XpbdFast`) from a settlement banner anchor driven by the environment wind!
4. **Structural Destruction (`nocturne::fracture`):**
   - Place a destructible stone pillar (`FractureStructure`) or hollow wooden crate (`fracture_hollow_box`) in the courtyard and trigger an impact so real fractured Rapier rubble shards tumble across the wet cobblestones!
5. **Per-Part Armor Penetration & Physical Presence (`nocturne::gameplay`):**
   - Place an armored sentinel (`HitboxRig::armored_knight()`) and fire two shots (one perpendicular penetration, one shallow glancing ricochet) rendering visible impact sparks/tracers; also run `WeaponObstructionSolver` against a courtyard wall and assert pullback > 0 before wall clip.
6. **Spatial Audio Occlusion (`nocturne::audio`):**
   - Populate an `AcousticScene` from the settlement walls & doorway portal, walk a listener from the rainy courtyard into the sheltered cottage, and render a deterministic 3.0 s stereo WAV proving measurable high-frequency muffling indoors!

---

## 3. Acceptance Criteria & Deliverables

- **A1 (Build & Automated Tests):**
  - `cd /data/nocturne-scratch/w6-8-outside-game && nice -n 10 cargo test --release` passes with **0 warnings**, **0 `unsafe`**, testing: (1) `nocturne::Game` tick determinism, (2) settlement + hinged door physics, (3) armor penetration vs ricochet + weapon wall pullback, (4) indoor audio muffling (`centroid_indoor < centroid_outdoor * 0.75`).
- **A2 (Rendered Captures, Video & Audio in `/data/nocturne-scratch/w6-8-outside-game/out/`):**
  - `outside_game_action.png` (`1280×800`) — rainy courtyard view showing procedural buildings, wet glistening cobblestones, fluttering cloth banner, shattered pillar rubble, armored guard with penetration/ricochet tracers, 0 wgpu validation errors.
  - `outside_game_interior.png` (`1280×800`) — warm dry furnished cottage interior looking out through the swung-open hinged door into the rainy courtyard!
  - `outside_game_demo.mp4` (`960×600`, 120 frames, 30 fps, `4.0 s`, H.264 `yuv420p`) — live 4-second sequence showing fluttering cloth, pillar collapse, armored impact sparks, rain & swinging door.
  - `outside_game_audio.wav` (48 kHz stereo 16-bit, 3.0 s) — outdoor storm → indoor cottage muffled audio clip.
- **A3 (Honest Developer Report):**
  - `/data/nocturne-scratch/w6-8-outside-game/FRICTION_REPORT.md` — candid report listing:
    1. Every subsystem that worked cleanly out of the box from `docs/ENGINE_GUIDE.md` + `nocturne` facade.
    2. Any missing prelude re-exports, doc mismatches, awkward type conversions, or compile friction encountered (zero sugarcoating!).
    3. Verdict: **PASS** / **PASS WITH MINOR FRICTION** / **BLOCKED**.
- **A4 (Engine Untouched):**
  - `/data/nocturne` has **zero** modified or untracked files created by this task (`git status --short` clean).
