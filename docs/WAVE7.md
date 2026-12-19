# Wave 7 — Universal Blueprint-Over-Grammar Cities, Any-Topology Rigging, GPU Dual-Quaternion Skinning & AAA Combat Animation

Wave 7 (completed Dec 2026, including the post-audit engine pillars) proves two foundational engine capabilities end to end on real hardware (Intel Lunar Lake Vulkan, `1920×1200` High + TAA, `0` warnings, `0` `unsafe` in the rendering/rigging/animation/asset crates, `0` wgpu validation errors, zero edits to the separate Kestrel Range game repository):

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

## Core Engine Pillars (Post-Wave 7 Honest Audit) — Completed

Visual review of the Wave 7 / Wave 8.4 city and boss-fight showcases revealed that further tweaking monolithic
showcases hits a real **core engine ceiling**. The audit identified three engine-first pillars — production
animation runtime, modern lighting/reflections/grounding, and real PBR assets plus reusable ECS/world
systems — to be proven on small, ruthless technical test rigs instead of 6,000-line one-off examples. All
three pillars are now implemented, wired into reusable engine crates and checked off with the proofs below.

### Pillar 1 — Production Animation Runtime (`crates/nocturne_anim` + `crates/nocturne_physics` + `crates/nocturne_world`)

- [x] **Composable Animation Graph & `AnimPlayer` ECS component**: `AnimGraph` with masked `AnimLayer`s,
  exact `AdditiveLayer` deltas, quintic `Inertializer` transitions and post-graph warping/IK hooks lives in
  `crates/nocturne_anim/src/graph.rs`. The plain-data `AnimPlayer` component and its `World` CRUD/iteration
  helpers live in `crates/nocturne_world/src/anim_player.rs`; the reusable `AnimWorldBridge` and
  `step_world_anim_players` ECS system live in `crates/nocturne/src/lib.rs`, proven by
  `crates/nocturne/tests/anim_player_bridge.rs` (deterministic root motion, notifies and pause behavior).
- [x] **Motion Matching (Pose Search Database + Trajectory Predictor)**: `TrajectoryPredictor` (critically
  damped `+0.2/0.4/0.6 s`), `MotionFeature`/`FeatureWeights`, flat `MotionDatabase` and `MotionMatcher` live
  in `crates/nocturne_anim/src/motion_matching.rs`; smooth starts/stops, gait changes and 180° pivots are
  exercised through the locomotion gym in `crates/nocturne_anim/tests/wave7_locomotion_gym.rs`.
- [x] **Pose Warping (Stride, Orientation & Slope) + Motion Warping**: `StrideWarper`,
  `OrientationWarper`, `SlopeWarper` and `MotionWarper`/`MotionWarpTarget` live in
  `crates/nocturne_anim/src/warping.rs`; the gym verifies 18° slope and 180° pivot warping plus a
  target-aligned motion-warped attack arriving at `0.0000 mm` error.
- [x] **Full-Body IK (FBIK) + Multi-Raycast Quadruped/Biped Terrain Foot Placement**: analytic two-bone IK,
  FABRIK, `apply_foot_locking`, `FootLockState` and `QuadrupedGaitSolver` (pelvis pitch/roll adaptation,
  stance paw locking and swing arcs) live in `crates/nocturne_anim/src/ik.rs` and
  `crates/nocturne_anim/src/quadruped_gait.rs`. `crates/nocturne_anim/tests/wave7_locomotion_gym.rs` measures
  `0.0005 mm` biped stance foot step slip (`0.0003 mm` pin slip) on flat/18° slope/0.22 m stair/180° pivot
  and `0.0002 mm` quadruped paw terrain-tracking error (`0.0003 mm` stance slip) on ±0.35 m sinusoidal hills.
- [x] **Articulated Ragdoll & PD-Controlled Physical Animation**: Rapier `ActiveRagdollChain` (anchored capsule
  chain), `AngularPdMotor`, `AngularLimits`, `JointDesc::SphericalMotor` and `apply_impulse_at_point` live in
  `crates/nocturne_physics/src/ragdoll.rs` and `crates/nocturne_physics/src/joint.rs`. The gym's lateral-hit
  flinch test measures `364.5 mm` peak lateral deflection, settles to a `0.34 mm` rest error and recovers to
  `0.19 mm` of the target tip pose (`0.16 mm` link-centre error).
- [x] **Clean locomotion/IK/impact gyms on artist/mocap-style rigs**: `crates/nocturne_anim/tests/wave7_locomotion_gym.rs`
  (`wave7` gym: `biped_locomotion_gym_flat_slope_stair_pivot_and_motion_warp`,
  `quadruped_multi_paw_tracks_sinusoidal_hills_without_nan`,
  `articulated_pd_motor_impact_flinch_and_recovery`) runs 3/3 in `0.04 s` CPU; rig and combat deformation
  suites live in `crates/nocturne_rig/tests/rig_qa_tests.rs` and
  `crates/nocturne_anim/tests/anim_combat_tests.rs`. Proof command:
  `nice -n 10 cargo test --release -p nocturne_anim --test wave7_locomotion_gym`.

### Pillar 2 — Modern Lighting, Crisp Reflections & Grounding (`crates/nocturne_render`)

- [x] **Hi-Z Depth Pyramid + Crisp Full-Res SSR + Reflection Probe/Cubemap Fallback**: reverse-Z Hi-Z chain
  and full-resolution roughness-gated SSR with temporal denoising and clearcoat SSR live in
  `crates/nocturne_render/src/passes/hiz.rs`, `crates/nocturne_render/src/passes/ssr.rs`,
  `crates/nocturne_render/src/shaders/hiz.wgsl` and `crates/nocturne_render/src/shaders/ssr.wgsl`.
  `ReflectionProbeDesc` and `Renderer::set_reflection_probe` (GGX-prefiltered `Rgba16Float` cubemap with
  box projection and 1×1 inert fallback) live in `crates/nocturne_render/src/reflection_probe.rs`. Proofs:
  `crates/nocturne_render/tests/hiz_ssr.rs` (odd `321×201` Hi-Z texel-exact max chain, night wet-street
  calibration and puddle/damp split) and `crates/nocturne_render/tests/photoreal_materials.rs`
  (`clearcoat_lacquer_ssr_reflection_and_wet_weathered_sheen`,
  `reflection_probe_fallback_illuminates_glossy_sphere_without_ssr`), all with 0 wgpu validation errors.
- [x] **Local Light Shadow Atlas**: a cached `2048×2048` reverse-Z depth atlas partitioned into 16 `512×512`
  tiles (`LOCAL_SHADOW_TILES = 16`, `LOCAL_ATLAS_GRID = 4`) supports shadow-casting spot lights and six-face
  point lights with round-robin refresh, PCF sampling and in-place clear. Implementation lives in
  `crates/nocturne_render/src/passes/shadows.rs`, `crates/nocturne_render/src/shaders/shadow_sampling.wgsl`
  and `crates/nocturne_render/src/shaders/shadow_clear.wgsl`. Proofs:
  `crates/nocturne_render/tests/volumetric_shadows.rs` verifies the six-spot + one-point night alley scene
  (pillar shadow attenuation ratio `< 0.15`) and zero light leak through a solid wall (signed mean channel
  delta `< 0.08 / 255`, max channel diff `<= 8`).
- [x] **Volumetric Froxel Fog + Refined GTAO & Contact Shadows**: quality-scaled 3D `Rgba16Float` froxel fog
  (`Off` through `Ultra`, `96×54×32` to `160×90×96`) with temporally reprojected in-scatter from sun/moon,
  clustered local lights and ambient fill lives in
  `crates/nocturne_render/src/passes/volumetric_fog.rs` and
  `crates/nocturne_render/src/shaders/volumetric_fog.wgsl`. Stronger grounding comes from retuned `GtaoTuning`
  (`crates/nocturne_render/src/passes/gtao.rs`), the finer screen-space sun contact shadow in
  `crates/nocturne_render/src/shaders/shadow_sampling.wgsl`, and the brightest-local-light contact shadow in
  `crates/nocturne_render/src/shaders/local_lights.wgsl`. Proofs:
  `crates/nocturne_render/tests/volumetric_shadows.rs` (`volumetric_cones_and_pillar_shadows_night_alley`,
  `shadow_atlas_has_zero_light_leak_through_solid_wall`) and
  `crates/nocturne_render/tests/photoreal_materials.rs`
  (`photoreal_material_and_grounding_calibration`: 3 cm seam luma ratio average `0.533 < 0.65`; clearcoat
  sphere peak luma `10.77 -> 22.55`), plus the `1920×1200` High timing-budget test in the same file.

### Pillar 3 — Real PBR Asset Pipeline & ECS/World Unification (`crates/nocturne_asset` + `crates/nocturne_render` + `crates/nocturne_world`)

- [x] **Engine PBR photorealism pass — clearcoat lacquer, porous weathering & organic shading**: two-layer
  clearcoat (`MaterialDesc::{clearcoat, clearcoat_roughness}`), porous micro-grain and vertical rain-runoff
  weathering (`MaterialSettings::weathering`), organic `subsurface` scattering and Charlie `sheen` cloth lobe
  (`MaterialDesc::{subsurface, subsurface_color, sheen, sheen_roughness, sheen_color}`) live in
  `crates/nocturne_render/src/types.rs`, `crates/nocturne_render/src/settings.rs` and the shaders under
  `crates/nocturne_render/src/shaders/` (`pbr.wgsl`, `surface.wgsl`, `ambient.wgsl`, `forward.wgsl`,
  `material_textures.wgsl`). `crates/nocturne_render/tests/photoreal_materials.rs` verifies clearcoat SSR,
  wet-weather clearcoat sheen, backlit organic subsurface and grazing cloth sheen, with measured combined
  added forward GPU overhead of `+0.295 ms` median in the clean calibration run at `1920×1200` High
  (budget `< 0.5 ms`; reruns typically `+0.3 ms`).
- [x] **First-class photogrammetry PBR pack loader & artist-rigged glTF pipeline**: `PbrTexturePack` and
  `load_pbr_pack` in `crates/nocturne_asset/src/pbr_pack.rs` load separate or packed CC0 albedo/normal/ORM
  maps with sRGB/resize/JPEG/normal-orientation handling (`crates/nocturne_asset/examples/pbr_pack_check.rs`,
  `crates/nocturne_asset/src/pbr_pack.rs` tests); glTF 2.0 `skins`/`animations` import and rigged GLB export
  live in `crates/nocturne_asset/src/glb.rs`, `crates/nocturne_rig/src/glb_export.rs` and
  `crates/nocturne_rig/tests/rig_qa_tests.rs`.
- [x] **3×3 km progressive world streaming, `CityBlueprint` and playable `--play` driving showcase**:
  deterministic three-ring `WorldStreamer` in `crates/nocturne_world/src/streaming.rs` (budgeted loads,
  lookahead, hysteresis and stale-token handling), generic `CityBlueprint`/`ArchitectureGrammar`/`RoadGraph`
  in `crates/nocturne_procgen/src/city_plan.rs` and `crates/nocturne_procgen/src/grammar/`, and the
  7-district `CityBlueprint::cyberpunk_metropolis_3km` driving showcase with interactive `--play` mode in
  `crates/nocturne_procgen/examples/cyberpunk_city_3km.rs` (measured `65.2 FPS @ 1920×1200 High` on Intel
  Lunar Lake; 178 km internal road graph, 75 live AI cars, `--play-smoke-ticks` headless CI check).
- [x] **`nocturne_vehicle` archetypes, articulated doors and FPS camera modes**: nine calibrated
  `VehicleClass`/`VehicleArchetype` bundles (`crates/nocturne_vehicle/src/archetypes.rs`), `VehicleArticulation`
  spring-damped doors/occupancy/lights (`crates/nocturne_vehicle/src/articulation.rs`) and `VehicleCameraRig`
  TPS/FPS cockpit/hood/free-look modes (`crates/nocturne_vehicle/src/camera.rs`), proven by
  `crates/nocturne_vehicle/tests/vehicle_archetypes_d2d3.rs`.
- [x] **`nocturne_audio` WAV/neural vehicle audio bank**: `AudioClip`, `VehicleAudioBank`, `VehicleAudioFrame`,
  `VehicleAudioPlayer` and `compute_doppler_pitch` in `crates/nocturne_audio/src/vehicle_audio.rs` provide
  WAV stem loading, RPM crossfade, cabin filtering, foley one-shots and deterministic synthetic fallback;
  `crates/nocturne_audio/tests/vehicle_audio_tests.rs` verifies WAV round-trip, spectral crossfade, Doppler,
  foley triggers, determinism and cabin attenuation.
- [x] **`nocturne_ai` multi-lane traffic**: engine-generic `TrafficNetwork`/`TrafficSim` with IDM car-following,
  signalized grid intersections, red-light stops, obstacle yielding and focus-bubble recycling lives in
  `crates/nocturne_ai/src/traffic.rs`; `crates/nocturne_ai/tests/traffic_tests.rs` passes the 100-agent
  3×3 km grid stress test (measured `0.026 ms/tick` release CPU) plus signal, player-obstacle, recycling and
  deterministic-replay coverage.
