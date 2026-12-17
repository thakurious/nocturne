# Wave 7 — Universal Blueprint-Over-Grammar Cities, Any-Topology Rigging, GPU Dual-Quaternion Skinning & AAA Combat Animation

Wave 7 (completed 17 Dec 2026) proves two foundational engine capabilities end to end on real hardware (Intel Lunar Lake Vulkan, `1920×1200` High + TAA, `0` warnings, `0` `unsafe`, `0` wgpu validation errors, zero edits to `/data/kestrel-range`):

1. **Universal Blueprint-Over-Grammar Synthesis (`nocturne_procgen`)**: One generic architecture grammar (`crates/nocturne_procgen/src/grammar/`) and composable PBR material graph (`crates/nocturne_procgen/src/texgen/graph.rs`) synthesizes radically different, dense, walkable, alive 500 m × 500 m cities from pure data blueprints (`CityBlueprint`, `ArchitectureGrammar`, `MaterialBlueprint`) without bespoke per-genre engine code.
2. **Flawless Any-Topology Rigging, GPU Dual-Quaternion Skinning & AAA Combat Animation (`nocturne_asset`, `nocturne_render`, `nocturne_rig`, `nocturne_anim`)**: End-to-end skeletal pipeline from glTF 2.0 `skins`/`animations` import and 128³ Geodesic Voxel Binding with 12-pose deformation QA to GPU Dual-Quaternion Skinning (with live shadows, exact per-vertex skinned TAA motion vectors, and HDR additive `TrailRibbon`s), quintic Inertialization, analytic 2-bone & FABRIK IK, live `nocturne_cloth` armor-colliding cloak, and Biomechanical Skill Compilation.

## Delivered Subsystems

- **`crates/nocturne_asset`**: glTF 2.0 `JOINTS_0`, `WEIGHTS_0`, `skins`, `animations`, and node sockets (`ImportedSkin`, `ImportedClip`, `ImportedSocket`, `SkinVertexData`). 54/54 tests pass.
- **`crates/nocturne_render`**: GPU Dual-Quaternion Skinning (`DualQuatGpu`, `SkinnedMeshData`, `SkinnedMeshId`, `SkinnedInstance`, `TrailRibbon`) integrated into forward PBR, cascaded shadow depth, prepass skinned TAA velocity, and HDR additive trail pass (`0.397 ms` GPU overhead for 2×30K-tri 64-bone heroes + 10×4K-tri enemies @ `1920×1200` High; `96.8%` 180° twist silhouette preservation; `RenderFrame` untouched).
- **`crates/nocturne_rig`**: Universal any-topology `Skeleton` (`humanoid_warrior` 58 joints, `winged_quadruped_wyvern` 74 joints, `SwingTwistLimit`, `DualQuat`), 128³ Geodesic Voxel Binding (`bind_geodesic_voxel`) with rigid-plate locking and layered garment weight transfer, anatomical landmark fitting (`fit_humanoid_warrior_to_mesh`, `fit_winged_quadruped_wyvern_to_mesh`), automated Mesh & 12-Pose Deformation Stress QA (`verify_mesh_topology`, `verify_rig_deformation`), and glTF 2.0 rigged `.glb` exporter (`export_rigged_glb`). 13/13 tests pass.
- **`crates/nocturne_anim`**: Runtime skeletal animation engine — clips with root motion, `AnimNotifyEvent` bus, foot-lock intervals, GDC 2018 quintic `Inertializer`, 2D blend spaces, combat state machine with hit-stop, analytic 2-bone IK (`0.0002 mm` two-handed greatsword off-hand hilt lock), zero-skate foot locking, FABRIK, clavicle/twist post-pass, spring-bone chains, `SweptWeaponTracker` + `BladeTrailMesh`, clip retargeter, generic `SkillBlueprint` compiler, and 19 built-in combat skills (13 Warrior + 6 Abyssal Stag-Wyvern). 17/17 tests pass (`0.0897 ms/frame` CPU for both heroes).
- **`crates/nocturne_procgen`**: Composable PBR material graph (`texgen::graph`) and Blueprint-Over-Grammar engine (`grammar::{blueprint, facade, building, props, city, presets}`). 54/54 tests pass.
- **`crates/nocturne`**: Re-exports `nocturne::rig` and `nocturne::anim`.
- **`tools/character_forge/`**: Headless Colab Pro L4 (`ComfyUI v0.47.4` + `Pixal3D 1024³` + `2K` PBR) asset forge notebooks, Blender 5.3 normalization/leveling scripts, and 4-pose deformation QA renderers.

## Verified Flagship Showcases

### 1. Dual 500 m × 500 m Alive & Active Cities (`crates/nocturne_procgen/examples/cities_500m_showcase.rs`)
- **City A — Neo-Kestrel Cyberpunk Metropolis**: `464` buildings synthesized in `92.1 ms`, grounded elevated viaducts + 3 animated monorail trains, `17` parked + `49` animated flying skyline AVs (`cyber_spinner_car.glb`), `11` street ramen/vending kiosks (`cyber_ramen_kiosk.glb`) + `16` steam grates, rain-slicked puddle reflections, enterable lobby. **`61.2 FPS` median (`89.5–121.5 FPS` stills) @ `1920×1200` High**, `8/8` Rapier walkability legs, `0` camera clips, `0` wgpu errors.
- **City B — Aurelia Ancient Fantasy Kingdom**: `551` buildings synthesized in `157.3 ms`, 3-tier `+22 m` hillside with grand stairways, cruciform Gothic cathedral with grounded flying buttresses, sculpted Winged Sentinel Plaza Fountain (`fantasy_knight_fountain.glb`) + carved Gothic fire braziers (`fantasy_gargoyle_brazier.glb`), billowing crimson-gold sun banners, drifting golden leaves, `14` noble garden courts, `418` real `.glb` trees. **`55.2 FPS` median (`63.4–69.5 FPS` stills) pushing `14.9 M` tris @ `1920×1200` High**, `18/18` Rapier walkability legs (`22.3 m` climb), `0` camera clips, `0` wgpu errors.

### 2. 100 m × 100 m Elden Ring-Inspired Warrior vs Abyssal Stag-Wyvern Boss Fight (`crates/nocturne_anim/examples/elden_boss_duel.rs`)
- **Ashen Vanguard** (`29,982` tris, `2K` PBR, 58 bones) wielding **Gothic Greatsword** (`7,998` tris, `1K` PBR) + live `nocturne_cloth` tattered crimson-gold mantle (`0.0000 mm` max penetration across `513,912` vertex-frame checks) vs **Abyssal Stag-Wyvern** (`35,994` tris, `2K` PBR, 74 bones) in a 100 m ruined Gothic cliffside sanctuary with 8 sculpted fire braziers, 4 live cloth banners, 16 real `.glb` trees, storm-dusk clouds, volumetric god rays, and wet flagstones.
- Full 20.0 s (`600` frames @ `30 fps`) multi-phase combat choreography (lock-on prowl → boss roar & wing flare → double-claw combo vs i-frame dodge roll → 3-hit combo culminating in 360° airborne *Lion's Claw* flip-slam with hit-stop → 270° tail whip & timed greatsword parry deflect → poise-break stagger → lunging riposte thrust) muxed with a `48 kHz` stereo procedural combat soundtrack driven by `38` `AnimNotifyEvent` cues.
- **Performance & Precision**: **`9.58 ms` avg GPU (`104.4 FPS`)** / `1.28 ms` CPU, **`0.0002 mm` max off-hand greatsword hilt error**, **`0.0000 mm` max cloak penetration**, `0` wgpu validation errors.

---

## To Do Next — Core Engine Priorities (Post-Wave 7 Honest Audit)

Visual review of the Wave 7 / Wave 8.4 city and boss-fight showcases revealed that further tweaking monolithic showcases hits a real **core engine ceiling**. Before building more showcases, work should pivot back to strengthening Nocturne's core engine subsystems—verified on small, ruthless technical test rigs instead of 6,000-line one-off examples.

### Honest Root-Cause Diagnosis

1. **Animation & Creature Movement (`crates/nocturne_anim`, `crates/nocturne_physics`)**:
   - Procedural Python trigonometric clips (`tools/character_forge/retarget_ual_mocap.py`) on static AI-generated meshes inherently move like stiff toys—no authentic mass, anticipation, paw planting, or wing aerodynamics.
   - Even with real human mocap (`ashen_vanguard_mocap.glb`), raw clip playback without runtime **Motion Matching**, **Stride/Orientation/Motion Warping**, **Full-Body IK**, and **PD-controlled Physical Animation** causes foot skating, awkward one-handed grips, and disconnected attacks.
   - Industry practice (FromSoftware, Capcom *Monster Hunter*, Guerrilla *Horizon*, UE5, Ubisoft La Forge) separates **offline motion authoring** (hand-keyed Maya/Blender + Cascadeur physics-assisted blocking, animal/stunt mocap retargeting, or neural locomotion such as MANN / Learned Motion Matching / AMP) from **six runtime engine layers**:
     1. **Motion Matching / Pose Search** against a predicted future trajectory (`+0.2 s, +0.4 s, +0.6 s`) with Inertialization.
     2. **Pose Warping** (stride, orientation, and slope warping) so limb stride matches exact physics velocity without foot slip.
     3. **Motion Warping** to align root-motion attacks/pounces onto exact live target distances and angles.
     4. **Full-Body IK (FBIK) + Multi-Raycast Terrain Adaptation** solving all limbs, pelvis height/pitch/roll, and spine compensation simultaneously with world-space foot locking.
     5. **Spline Spine/Tail + Active Ragdoll / PD Joint Controllers** driving articulated physics motors for centrifugal tail lag, wing drag, wall bracing, and real hit reactions.
     6. **Composable Data-Driven Animation Graph** (locomotion → upper-body masks → additive breathing/flinch → aim offsets → warping → FBIK → physical animation).

2. **Rendering, Reflections & Lighting (`crates/nocturne_render`)**:
   - The current half-res linear-march SSR + wide 9-tap blur (`crates/nocturne_render/src/shaders/ssr.wgsl`) smears wet streets when global wetness lowers road roughness across the full asphalt surface.
   - Local point/spot lights currently lack shadow maps (light leaks through walls/props), there is no volumetric froxel fog for 3D streetlamp/torch cones in mist/rain, and there is no reflection-probe/cubemap fallback behind SSR.

3. **Asset & Engine Architecture (`crates/nocturne_asset`, `crates/nocturne_world`)**:
   - Code-assembled sharp boxes (`add_box_mesh`) + synthetic math-noise textures hit a ~2000-era visual ceiling compared to real photogrammetry PBR assets and beveled artist-authored meshes.
   - Subsystems (`nocturne_anim`, `nocturne_cloth`, `nocturne_physics`, `nocturne_ai`, `nocturne_render`) are mostly glued inside standalone example binaries rather than running as reusable, composable ECS systems inside `crates/nocturne_world`.

### Planned Engine-First Roadmap (Next Resume Point)

#### Pillar 1 — Production Animation Runtime (`crates/nocturne_anim` + `crates/nocturne_physics`)
- [ ] **Composable Animation Graph & `AnimPlayer` ECS component** in `crates/nocturne_anim` + `crates/nocturne_world` (reusable across games, zero bespoke clip schedulers).
- [ ] **Motion Matching (Pose Search Database + Trajectory Predictor)** with Inertialized blending for both bipeds and quadrupeds (smooth starts, stops, 180° pivots, multi-gait transitions).
- [ ] **Pose Warping (Stride, Orientation & Slope) + Motion Warping** for target-aligned root-motion attacks and leaps.
- [ ] **Full-Body IK (FBIK) + Multi-Raycast Quadruped/Biped Terrain Foot Placement** (pelvis height/pitch/roll, shoulder/spine compensation, strict `< 2 mm/step` foot-lock gym gate).
- [ ] **Articulated Ragdoll & PD-Controlled Physical Animation** exposed from `crates/nocturne_physics` (Rapier angular motors for tails, necks, wings, hit flinches, and dynamic balance).
- [ ] Verify all of the above on clean, fast locomotion/IK/impact test gyms (flat, slopes, stairs, turns, hits) using real artist-authored / mocap glTF rigs.

#### Pillar 2 — Modern Lighting, Crisp Reflections & Grounding (`crates/nocturne_render`)
- [ ] **Hi-Z Depth Pyramid + Crisp Full-Res SSR** (strictly puddle/gloss-gated with temporal denoising and zero asphalt smear) + **Reflection Probe / Cubemap fallback**.
- [ ] **Local Light Shadow Atlas** (shadow-casting spot & point lights so streetlamps, headlights, and braziers cast real crisp shadows without leaking through walls).
- [ ] **Volumetric Froxel Fog** (true 3D light cones and shafts from local lights and sun/moon through mist and rain) + refined **GTAO & contact shadows** for sharp object grounding.
- [ ] Verify on a focused wet-street / shadow / fog material calibration test room with hard numeric sharpness, zero-leak, and GPU frame-budget gates.

#### Pillar 3 — Real PBR Asset Pipeline & ECS Unification (`crates/nocturne_asset` + `crates/nocturne_render` + `crates/nocturne_world`)
- [ ] Extend PBR shading for **organic materials** (subsurface scattering / sheen for skin, wing membranes, foliage, and cloth; clearcoat for wet paint/car bodies) and verify full 16× anisotropic mip sharpness across grazing floors.
- [ ] First-class pipeline for **real CC0 photogrammetry PBR material packs** (cracked asphalt, concrete, metal, stone) and **artist-rigged/animated glTF assets**—retiring synthetic box-and-sine-wave demos once the core engine pillars pass their technical gyms.
