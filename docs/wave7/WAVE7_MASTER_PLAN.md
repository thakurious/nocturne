# Nocturne Wave 7 Master Plan — AAA Character/Creature Pipeline & Universal Blueprint-Over-Grammar Engine

> **Status:** Approved & Locked by Owner (no code written yet — ready to start Wave 7 on owner go-ahead)
> **Owner's Core Mandate:**
> 1. **Core Pillar A — Model Creation, Universal Rigging & Complex Combat Animation:** Proven by an *Elden Ring*-inspired **Armored Warrior** executing complex greatsword skills/maneuvers against an **Enemy Complex Creature** executing complex multi-limbed skills — with **strict rejection** of anything short of AAA fluid movement, zero body/clipping bugs, and zero mesh/skinning bugs.
> 2. **Core Pillar B — Universal Blueprint-Over-Grammar Principle Everywhere:** Never hardcode genre "packs" as engine architecture. Every subsystem (architecture/cities, materials, characters/creatures, terrain, foliage, weather, vehicles, audio) provides theme-agnostic structural grammars + guaranteed physics/render contracts, while AI or designers compose *any* setting as data blueprints.
> 3. **Sequencing:** Pillars A and B are built together as the core of Wave 7, preceded by a short W6-8 ergonomics cleanup, and followed by the remaining Wave 7 gameplay/space/tooling systems ahead of the 3-genre playable vertical-slice milestone.

---

## 1. The Architectural Law: "Blueprint-Over-Grammar" Across Every Engine Crate

Hardcoded theme packs (`Medieval`, `SciFi`, `Modern`) fail the moment an AI or designer asks for *"a flooded Art-Deco metro station"*, *"an ash-choked gothic viaduct"*, or *"a 6-limbed obsidian wyvern"*. Conversely, asking an AI to emit raw vertices/keyframes from scratch produces broken UVs, jammed doors, candy-wrapper limbs, foot sliding, and physics explosions.

**Nocturne's Core Design Law:** *Engine code implements universal physical, geometric, and biomechanical grammars with hard correctness invariants. Genres, styles, worlds, creatures, and materials are purely composable data blueprints (JSON/Rust structs) feeding those grammars.*

| Engine Domain | Theme-Agnostic Grammar (Engine Crate) | Composable Blueprint (Data / AI-Authored) | Guaranteed Engine Invariants |
|---|---|---|---|
| **Characters & Creatures** | Anatomy Graph (`Spine`, `Limb`, `Wing`, `Tail`, `Head/Jaw`, `ArmorOverlay`, `WeaponSocket`), Geodesic Voxel Binding, Dual-Quaternion Skinning, Whole-Body Biomechanical Skill Solver | `AnatomyBlueprint` + `SkillBlueprint` (humanoid knight, winged quadruped beast, spider, mech, alien) | Manifold quad topology at joints, 0 inverted tris, 0 candy-wrapper twist, 0 rigid-armor stretch, 0 foot skate |
| **Architecture & Worlds** | Split-Grammar Facades (CGA-style bay/floor/window/rib/balcony/roof/signage rules), Circulation Solver (stairs, ramps, doorways, elevators), Street/Site Graph (`Grid`, `Organic`, `Radial`, `Terraced`, `MultiLevel`) | `ArchitectureBlueprint` + `SiteBlueprint` (medieval town, neon cyberpunk megablock, brutalist military base, cathedral, space station) | Grounded foundations (0 floating corners), walkable stairs/ramps, working hinged/sliding doors, auto `shelter_boxes` (dry interiors), auto `acoustic_portals`, Rapier colliders |
| **Materials & Surfaces** | Composable Layered Material Graph (`BasePattern`, `MicroDetail`, `Wear/Weathering`, `EmissiveMask`, `Clearcoat/Wetness`) + `SHADER_SKILL.md` custom WGSL | `MaterialBlueprint` (wet neon asphalt, oxidized filigree steel, alien chitin, aged sandstone, holographic glass) | 100% tileable, physically plausible PBR albedo/normal/ORM ranges, zero NaN/fireflies |
| **Terrain & Foliage** | Quadtree GPU terrain + erosion + biome blending; GPU grass + impostor foliage (`nocturne_terrain`, `nocturne_foliage`) | `TerrainBlueprint` + `FoliageBlueprint` (already proven in Wave 5!) | 60+ FPS streaming, zero seam cracks, seamless horizon grass melt |
| **Weather & Sky** | Bruneton atmosphere + volumetric clouds + precipitation + wetness/snow + `EnvironmentMode::{Planet, Space}` | `AtmosphereBlueprint` + `ClimateProfile` (Earth seasons, Caelid ash/ember storm, toxic rain, deep space nebula) | Shelter dry exclusion, smooth temporal transitions, zero cloud banding |
| **Vehicles & Mobility** | Suspension/Pacejka wheel solver + tracked/hover + 6-DOF quaternion thrusters | `VehicleBlueprint` / `FlightRigBlueprint` | Deterministic 60 Hz stability, terrain/track interaction |
| **Acoustics & Combat** | BVH occlusion + portal diffraction + room RT60; layered obliquity armor + presence probes | `AcousticMaterial` + `HitboxRig` + `ProjectileSpec` | Zero audio-thread allocs, exact physical obliquity/ricochet |

---

## 2. Core Pillar A (Deep Design): Model Creation, Universal Rigging & AAA Combat Animation

### 2.1 Why Almost Every Character/Creature Pipeline Fails (The 7 Fatal Bugs)

Our architecture is engineered specifically to eliminate all 7 classic failure modes:

1. **Candy-wrapper twist & armpit collapse:** Linear Blend Skinning (LBS) pinches wrists/forearms during sword flourishes and folds shoulders inward during overhead swings.
   - *Fix:* **GPU Dual-Quaternion Skinning (DQS)** + automatic **twist-bone chains** (`upper_arm_twist`, `forearm_twist`, `thigh_twist`) + **clavicle/scapula coupled elevation** (raising an arm above 75° automatically rotates the clavicle upward!).
2. **Rubber-bending rigid armor:** Skinning steel pauldrons, breastplates, helmets, or greaves with smooth weights turns metal into stretching rubber.
   - *Fix:* **Dual-Layer Binding Classification** — rigid armor plates either mount to explicit **bone sockets** (`head`, `spine_upper`, `shoulder_l/r`, `forearm_l/r`, `shin_l/r`, `hand_r_grip`) or receive **rigid single-bone weight locking (`w = 1.0`)**, while organic under-layers (skin, tunic, chainmail, creature hide/wings/tail) get smooth **Geodesic Voxel Binding (GVB)** weights, and capes/tabards hand off to **`nocturne_cloth`**!
3. **Weight leakage across close surfaces:** Euclidean distance skinning leaks thigh weights across legs, armpit weights onto the ribcage, and tail weights onto hind legs.
   - *Fix:* **Geodesic Voxel Binding (SIGGRAPH 2013)** computes shortest paths strictly *inside* the voxelized interior volume of the mesh (zero cross-gap leakage), followed by topology-aware Laplacian smoothing clamped to max 4 bone influences per vertex.
4. **Bad mesh topology tearing at joints:** Coarse or poorly triangulated meshes kink, fold, and invert normals when knees/elbows/spines bend 120°+.
   - *Fix:* **Joint-Ring Quad Topology Rules + Automated Mesh QA Gate** (every bending joint must carry ≥ 3 concentric edge loops before export; 0 non-manifold edges, 0 degenerate/inverted triangles, verified outward normals & MikkTSpace tangents).
5. **Stiff puppet motion & foot sliding ("ice skating"):** Rotating individual bones linearly without full-body weight transfer or root motion looks robotic and disconnects feet from the ground.
   - *Fix:* **Whole-Body Biomechanical Skill Compiler + Root Motion + 2-Bone Foot/Hand IK** — skills are defined by **Center-of-Mass (CoM) momentum trajectories, ground-locked foot plant intervals, 3D Bezier weapon/claw strike arcs, kinetic-chain phase delays (hips → torso → shoulder → elbow → wrist → blade tip), and FromSoftware-style anticipation/active/follow-through easing curves**.
6. **Abrupt animation popping between states:** Linear cross-fades between mid-swing attacks and dodges cause limb-length shrinkage, weapon teleporting, and unnatural snapping.
   - *Fix:* **Inertialization Blending (GDC 2018 / UE5 standard)** — computes exact pose + angular velocity difference at transition time and decays the offset with a C2-continuous quintic polynomial, allowing instant, buttery-smooth interrupts from *any* frame of *any* skill into a dodge, parry, stagger, or combo chain!
7. **Disconnected weapon & body / self-clipping:** Off-hand drifts off a two-handed greatsword hilt; sword slices through own legs; creature legs clip through torso.
   - *Fix:* **Two-Handed Weapon Constraint IK** (locks off-hand palm + fingers onto a `hilt_secondary` socket on the greatsword every frame with `< 0.5 mm` error), **Anatomical Swing-Twist Joint Limits**, and an **Automated 12-Pose Combat Stress QA Harness** that programmatically fails any rig showing mesh self-penetration, area stretch `> 2.5×`, or inverted triangles!

---

### 2.2 End-to-End Architecture: 5 Clean Layers

```mermaid
flowchart LR
    A["1. Asset & Anatomy Creation<br/>(Blender 5.3 Anatomy Grammar<br/>+ High-to-Low PBR Bake<br/>OR External .glb Import)"] --> B["2. Mesh QA & Universal Rigger<br/>(nocturne_rig: Quad/Manifold QA,<br/>Any-Topology Skeleton,<br/>Geodesic Voxel Binding,<br/>Rigid-Plate Locking)"]
    B --> C["3. Biomechanical Motion &<br/>Skill Authoring<br/>(Whole-Body Skill Compiler,<br/>CC0 Mocap Retargeter,<br/>Root Motion + AnimNotifies)"]
    C --> D["4. Runtime Animation Engine<br/>(nocturne_anim: GLB Skins/Clips,<br/>State Machine + Blend Spaces,<br/>Inertialization, 2-Bone & FABRIK IK,<br/>Spring Chains, Hit-Stop)"]
    D --> E["5. GPU DQS Renderer &<br/>Combat Integration<br/>(nocturne_render DQS + Velocity<br/>+ Shadows + Blade Trails,<br/>nocturne_cloth Capes,<br/>nocturne_gameplay Hitboxes/Poise)"]
```

---

### 2.3 Detailed Component Breakdown

#### Layer 1 — Hybrid Model Creation Pipeline (Local Blender 5.3 Grammar + Optional Colab GPU Sculpt/Rig/Motion Forge)

Nocturne's **runtime is 100% local Rust + wgpu** (zero cloud dependencies at runtime), while **offline hero asset authoring supports TWO seamlessly unified paths** that both feed the exact same Mesh QA → Rig QA → `.glb` runtime pipeline:

1. **Path A — Local Blender 5.3 Universal Anatomy Grammar (Zero Cloud, Instant, Deterministic):**
   - Runs locally via headless **Blender 5.3.0** (`nice -n 10 blender --background --python ...`) from a structured **`AnatomyBlueprint`** JSON schema (`SpineModule`, `LimbModule`, `WingModule`, `TailModule`, `ArmorGarmentModule`, `WeaponModule`).
   - Best for hard-surface/modular characters, weapons, armor kits, mechs, rapid iteration, and clean retopology/baking.
2. **Path B — Colab GPU Neural Asset & Motion Forge (For True AAA Organic Hero Sculpting, Exotic Auto-Rigging & Motion Seeds):**
   - For high-detail organic FromSoftware-caliber heroes & boss creatures (ornate fluted dark-steel knights, muscular winged beasts, intricate sculpts that procedural scripts alone cannot match), we provide clean, reproducible **Colab GPU notebooks/scripts** using permissive open-weight models:
     - **High-Poly Hero Sculpting:** **TRELLIS / Hunyuan3D-2 / PartCrafter** (MIT/Apache-2.0 open weights) on Colab GPU (T4/L4/A100) from concept prompt/image → raw high-detail multi-part mesh + PBR textures (`~30–60 s` per hero!).
     - **Neural Any-Topology Auto-Rigging (Optional Upgrade over Voxel Rigger):** **UniRig / MagicArticulate** (open weights on Colab GPU) predicts anatomically accurate skeletons & base weights on *any* topology (humanoids, winged quadrupeds, dragons, multi-armed bosses, robed figures), exported as standard `.glb`.
     - **Neural Motion Seed Generation (Optional Upgrade over Pure Procedural):** **AnyTop** (arbitrary-skeleton diffusion motion: quadrupeds, dragons, bipeds) / **MoMask / MDM** on Colab GPU generates natural base motion seeds for complex acrobatic leaps, beast prowls, and sword flourishes.
   - **Mandatory Local Game-Ready Refinement Pass (Solves Every AI-3D Raw-Mesh Flaw!):**
     - Raw AI-generated meshes NEVER enter Nocturne directly. Every Colab `.glb` runs through our local **Blender 5.3 + `nocturne_rig` Production Refinery**:
       1. Clean quad retopology + **3+ concentric joint edge loops** around knees/elbows/shoulders/wings/tail (`18K–35K` game-ready triangles),
       2. High-poly → low-poly **2K Albedo (sRGB) + Normal (+Y OpenGL) + ORM (AO/Roughness/Metallic)** texture baking,
       3. Rigid armor plate isolation (socket/single-bone lock so metal never rubber-stretches) + separate `nocturne_cloth` cape/cloak mesh extraction,
       4. Geodesic Voxel Binding refinement / weight cleanup + `nocturne_anim` biomechanical post-pass (**0.0 cm foot-lock IK**, **`< 1 mm` two-handed sword hilt IK**, anatomical joint limits, root motion extraction, and `AnimNotify` timing),
       5. **Automated Mesh QA + 12-Pose Deformation Stress QA** before approval!

- **Automated Mesh QA Gate (runs on BOTH Path A & Path B before export):**
  - Verifies: `0` non-manifold edges, `0` degenerate zero-area faces, `0` inverted normals, valid UV island bounds `[0, 1]`, target triangle budget met, joint loop density met, watertight volumes, and clean separate cloth sub-mesh for cape/tabard.

#### Layer 2 — Universal Rigging Crate (`crates/nocturne_rig` — Pure Rust, MIT, Zero `unsafe`)

Works both on Blender Anatomy-Grammar exports AND on *any* arbitrary unrigged `.glb` mesh (humanoid or creature):

- **Skeleton Representation (`SkeletonDesc`, `JointDesc`):**
  - Hierarchical joints with `name`, `parent`, `bind_local: Transform`, `inverse_bind: Mat4`, `joint_role` (optional semantic role: `Pelvis`, `Spine`, `Clavicle`, `Shoulder`, `Elbow`, `Wrist`, `Hip`, `Knee`, `Ankle`, `Tail`, `Wing`, `Jaw`, `Custom`), and **anatomical swing-twist rotation limits** (`SwingTwistLimit { swing_y_rad, swing_z_rad, twist_min_rad, twist_max_rad }`).
  - **Sockets (`SocketDesc`):** Named local transforms attached to any bone (`hand_r_grip`, `hand_l_grip`, `back_sheath`, `cape_pin_l/r`, `mouth_vfx`, `blade_base`, `blade_tip`).
- **Auto-Rigger for Unrigged Meshes:**
  - *Voxelization & Interior Medial Graph:* Builds a clean watertight voxel occupancy grid (adaptive `96³–128³`) and extracts medial skeletons/landmarks for bipeds and quadrupeds/creatures, with optional AI-supplied landmark pins (`PinOverride`) for exotic multi-limbed creatures.
  - **Geodesic Voxel Binding (SIGGRAPH 2013):** Runs multi-source Dijkstra/Fast-Marching *strictly through interior voxels* from each bone segment to compute geodesic bone distances → smooth falloff weights → top-4 normalization → topology-aware Taubin/Laplacian weight smoothing (`3–6` passes) so bending transitions are silk-smooth and **never** leak across thighs or armpits!
  - **Automatic Rigid-Plate & Layered-Clothing Handling:** Connected mesh islands tagged as armor plates (or detected rigid shells over a body core) bind rigidly (`w = 1.0`) to their anchor bone so steel plates NEVER stretch like rubber; soft layered garments copy smoothed weights from the nearest underlying body surface (fixing the W9 VoxaGame limitation!).
- **Automated 12-Pose Deformation Stress QA (`verify_rig_deformation`):**
  - Runs headless in Rust/CPU (takes `< 0.5 s`!) on every rigged character: evaluates 12 extreme combat poses via DQS and checks:
    - `0` inverted/flipped triangles (signed dihedral/normal check),
    - max triangle area distortion `< 2.5×` on organic skin/hide and `< 1.02×` on rigid armor plates,
    - `0` NaN/Inf vertices,
    - arm-to-torso and thigh-to-thigh penetration clearance,
    - weapon socket alignment error `< 1.0 mm`.
  - **Hard Gate:** Any rig failing Deformation Stress QA is automatically rejected before rendering!

#### Layer 3 — GLB Skin/Clip Importer (`nocturne_asset`) & GPU Dual-Quaternion Skinning (`nocturne_render`)

- **`crates/nocturne_asset/src/glb.rs` (Additive, 100% Backwards-Compatible):**
  - Parse glTF 2.0 `JOINTS_0` (`u8`/`u16` → `[u16; 4]`), `WEIGHTS_0` (`f32`/`u8`/`u16` normalized → `[f32; 4]`), `skins` (`joints`, `inverseBindMatrices`, `skeleton`), `animations` (`channels` for `translation`, `rotation`, `scale`; `samplers` with `STEP`, `LINEAR`, `CUBICSPLINE`), and `extras` (sockets, rigid-plate flags, notify markers).
  - Add optional `SkinData` (`joints: Vec<[u16; 4]>`, `weights: Vec<[f32; 4]>`) on `MeshData` or dedicated `SkinnedMeshData` so static meshes pay **zero** extra memory or bandwidth!
- **`crates/nocturne_render` — GPU Dual-Quaternion Skinning (DQS) + Velocity + Shadows:**
  - **Dual-Quaternion Bone Palette Buffer:** Storage buffer storing current-frame AND previous-frame bone dual-quaternions (`DualQuat { real: vec4f, dual: vec4f }`, 32 bytes/bone — half the bandwidth of 4×4 matrices!) per skinned draw call.
  - **Why BOTH current AND previous bone palettes?** So **TAA motion vectors (`velocity` buffer)** are **100% exact per skinned vertex** during fast spinning sword slashes and leaping creature pounces — guaranteeing **ZERO TAA ghosting/smearing** on fast combat animation!
  - **Skinned Passes:**
    1. `prepass` (depth + exact skinned motion vectors + normals),
    2. `shadow_depth` (cascaded sun shadows cast accurately by every swinging sword, limb, wing, and tail!),
    3. `forward` (full PBR + GI + SSR + weather wetness/snow/blood-spatter + rim light).
  - **DQS Vertex Math (WGSL):** Shortest-path hemisphere sign alignment (`sign(dot(q0, qi))`) across all 4 bone weights → normalized dual-quaternion blend → exact rigid position + normal + tangent transformation with **zero volume collapse**!
  - **Perf Budget:** 2 hero characters (`~30K` tris each, `~65` bones each) + 10 background skinned enemies must add **`< 0.6 ms` GPU** at 1920×1200 High (holding **60+ FPS** on Intel Arc 140V).

#### Layer 4 — Runtime Animation & Combat Motion Engine (`crates/nocturne_anim` — Pure Rust, Zero `unsafe`)

- **Core Pose & Sampling:**
  - `Clip` (compressed quantized quaternion/translation keyframes + Hermite/cubic interpolation + `RootMotionTrack` + `Vec<AnimNotify>`).
  - `Pose` (local TRS array per joint + `root_delta: Transform` + global FK cache).
- **Blending & Transitions:**
  - **Inertialization Blender (`Inertializer`):** Stores pose + angular/linear velocity error at any cut/transition and blends it out with a C2-continuous quintic curve over configurable `blend_time_s` (`0.08–0.22 s`) — allowing crisp FromSoftware-style dodge cancels, parry interrupts, and stagger overrides from ANY animation frame!
  - **Layered & Masked Blending (`BoneMask`):** Upper-body combat actions over lower-body directional strafing; additive hit-flinch & breathing layers; 2D directional locomotion blend space (`velocity_x, velocity_z`).
- **Real-Time Procedural IK & Secondary Dynamics:**
  - **Analytic 2-Bone IK (`solve_two_bone_ik`):** Used for (1) **ground foot-locking** (planted feet stick to exact world coordinates during weight-bearing stance phases, blended seamlessly with `FootIkSolver` terrain normals — **0.0 cm foot sliding!**) and (2) **Two-Handed Weapon Off-Hand IK** (locks the warrior's left hand onto the greatsword's `grip_secondary` socket with pole-vector elbow control across every combo, spin, and parry!).
  - **FABRIK Multi-Bone IK (`solve_fabrik`):** Drives creature neck/head bite tracking, spine arching, wing folding, and warrior lock-on upper-torso aim!
  - **Clavicle Auto-Elevation & Twist Distribution:** Automatically lifts clavicles on overhead arm raises and splits forearm/upper-arm twist (`50%/50%`) onto twist bones.
  - **Spring-Chain Physics Bones (`SpringBoneChain`):** Verlet/damped-spring chains with angular cone constraints & capsule body collision for creature tail, mane, jaw, warrior helmet plume, and weapon tassels — running cleanly alongside **`nocturne_cloth`** (`XpbdFast` / `NeDoHero`) for the warrior's cape & tabard!
- **Combat Choreography & Feel Hooks:**
  - **Frame-Accurate `AnimNotify` Bus:** Emits `HitboxWindow { socket_start, socket_end, active }`, `IFrameWindow`, `ParryWindow`, `ComboBranchWindow`, `FootPlant { foot, pos }`, `TrailVfx { active, intensity }`, `AudioEvent`, `HitStopRequest { ms }`, `CameraTrauma`.
  - **Swept Blade-Arc Hit Detection:** Connects `blade_base → blade_tip` from `prev_frame` to `curr_frame` into a continuous swept quad/capsule against `nocturne_gameplay::HitboxRig` (so fast slashes NEVER tunnel through enemies, and glancing hits off armored plates spark & ricochet!).
  - **Blade Ribbon VFX (`TrailRibbon`):** Smooth Catmull-Rom glowing/air-distortion sword-slash ribbon mesh fed directly by `blade_base`/`blade_tip` socket history!
  - **Active Hit-Stop & Stagger:** Micro-freeze (`45 ms`) on heavy cleave connect + slight blade-impact recoil + directional additive flinch on enemy!

#### Layer 5 — Biomechanical Skill Compiler (`crates/nocturne_anim/src/skill_compiler.rs`)

This is the secret weapon that lets **AI or designers author complex, athletic, heavy combat maneuvers for ANY humanoid OR exotic creature** without needing a motion-capture studio for every monster:

- Instead of guessing raw Euler angles per bone, a **`SkillBlueprint`** describes a maneuver in **biomechanical phase space**:
  - `phases`: `[Anticipation, Strike, FollowThrough, Recovery]` (each with duration, easing curve, and `AnimNotify` windows).
  - `com_trajectory`: 3D Hermite curve of pelvis/Center-of-Mass height, forward lunge, lateral lean, and ballistic jump arc (e.g., *Lion's Claw* 360° leaping somersault slam!).
  - `foot_schedule`: explicit stance/plant windows vs airborne/stepping intervals (solver locks planted feet to world ground and computes natural knee/hip bend + lift/stride arcs during steps!).
  - `weapon_arc` / `effector_arcs`: 3D Bezier curves for the greatsword tip + blade roll angle (or creature claws/jaws/tail tip!), solved through full-body **kinetic-chain IK** (hips coil first → spine twists with `40 ms` lag → clavicle/shoulder follows → elbow snaps → wrist accelerates blade tip → body leans into heavy follow-through momentum!).
  - `balance_constraints`: keeps CoM grounded over support polygon during stances, tilts into centrifugal lean during spinning attacks, and applies compression squash on landing!
- **CC0 Mocap Retargeter (`retarget.rs`):** Also imports & proportionally retargets standard glTF/BVH humanoid mocap clips onto any humanoid rig with IK foot-lock & hand-grip preservation.

---

### 2.4 The Mandatory Proof Benchmark: *Elden Ring*-Inspired Warrior vs Complex Enemy Creature

Per your strict instruction, **we will NOT approve Pillar A until this exact combat showcase passes EVERY visual, anatomical, and kinematic gate at AAA quality:**

#### Fighter 1 — *Elden Ring*-Inspired Armored Warrior ("Ashen Vanguard")
- **Model (Blender 5.3 Grammar + 2K Baked PBR, ~25K–32K tris):**
  - Sculpted fluted dark-steel helm with recessed visor & flowing plume, layered asymmetrical shoulder pauldrons, weathered engraved cuirass over chainmail & leather belt, articulated gauntlets & greaves, separate tattered crimson/charcoal cloak (`nocturne_cloth` pinned to shoulders!), and a heavy 1.75 m etched steel greatsword with crossguard & fuller.
  - **Skeleton (~60 bones):** Full spine (pelvis + 3 spine + neck + head), clavicles, upper/lower arms + twist bones, wrists + simplified grip fingers, hips/thighs/shins/feet/toes + thigh twist bones, plume chain, `hand_r_grip` + `hilt_secondary` two-handed IK socket.
- **Complex Skill Repertoire (All Smoothly Chained via Inertialization + Root Motion!):**
  1. **Combat Guard & 360° Lock-On Circling Strafe** (weighted stance, subtle breathing, sword poised diagonally, grounded foot placement).
  2. **3-Hit Delayed Greatsword Combo:**
     - *Hit 1:* Heavy diagonal right-to-left cleave (deep hip coil anticipation → explosive kinetic-chain slash → blade-trail ribbon → heavy follow-through).
     - *Hit 2:* Reverse rising upward backhand sweep (seamless momentum carry from Hit 1 follow-through, off-hand locked on hilt!).
     - *Hit 3:* **360° Spinning Overhead Leaping Slam** (*Lion's Claw*-inspired: coiled crouch → airborne forward somersault arc → devastating downward vertical slam with ground dust shockwave & hit-stop!).
  3. **Directional Dodge Roll with I-Frames:** Explosive shoulder-tuck roll underneath the creature's sweeping tail/claw attack, springing smoothly back into combat guard!
  4. **Timed Greatsword Deflect / Parry + Lunging Thrust Riposte:** Plants rear foot, angles broad flat of blade into creature's claw strike (orange-gold sparks + camera trauma + stagger!), then drives a full-extension two-handed piercing lunge!

#### Fighter 2 — Complex Enemy Creature ("Abyssal Stag-Wyvern" / Quadruped-Winged Boss Beast)
Deliberately chosen as a **NON-humanoid complex multi-limbed boss creature** to prove our rigging & animation system works far beyond simple humanoids:
- **Model (Blender 5.3 Grammar + 2K Baked PBR, ~28K–35K tris):**
  - Predatory hunched quadruped torso with exposed obsidian-plated spine ridges, gnarled branching antler-horn crown, articulated hinged skull/jaw with fangs, muscular digitigrade forelegs & hindlegs with heavy scythe claws, tattered membranous **bat/draconic wings** folding along the back & flaring wide during leaps, and a **long whip-like barbed segmented tail**!
  - **Skeleton (~72 bones):** 5-segment spine + 3-segment sinuous neck + head + articulated lower jaw, 4 digitigrade multi-segment legs (scapula/hip → upper → lower → metatarsal → claw/toe), two 5-bone articulated wings, and an 8-bone active/spring-blended whip tail!
- **Complex Creature Skill Repertoire:**
  1. **Predatory Stalk & Circling Prowl:** Low-slung crouched quadrupedal gait with counter-balancing swaying tail, breathing ribcage, and locked-on snarling head tracking the warrior.
  2. **Coiled Rear-Up Double-Claw Rending Combo:** Shifts weight onto hind haunches, flares wings wide for dramatic silhouette telegraph, slams right foreclaw down (warrior dodge-rolls through!), immediately pivots into a left cross-swipe!
  3. **270° Whip-Tail Spin Sweep:** Coils spine and launches a high-speed sweeping arc with the 8-bone barbed tail (dynamic whip lag from base to tip!), kicking up dust & sparks on the stone floor.
  4. **Wing-Assisted Leaping Pounce & Ground Slam:** Spreads wings, springs airborne across 5 meters of the arena, crashes down with deep limb compression shockwave & dust burst, then recoils into a full **Poise-Break Stagger** when parried/riposted!

#### The Combat Arena & Visual Proof Deliverables
- **Scene:** Moody storm-lit ruined Gothic stone courtyard (built with Pillar B's Universal Grammar + wet stone reflections + drifting ash/ember mist + volumetric sun/moon shafts + `nocturne_cloth` tattered banners!).
- **Strict Zero-Bug Rejection Criteria (Every Single One Must Pass Before Approval):**
  1. **Zero Mesh Bugs:** `0` non-manifold edges, `0` inverted triangles, `0` tearing/spiking vertices across every single frame of the combat video.
  2. **Zero Body/Rigging Bugs:** `0` candy-wrapper wrist/armpinch collapse, `0` rubber-stretching steel armor plates, `0` arm-through-chestplate or leg-through-torso clipping, `0` floating sword hands (`hilt_secondary` error `< 1 mm`), `0` floating/sinking feet (`foot_contact_error < 1 cm`, `foot_slide_during_plant < 2 cm`).
  3. **Zero Visual/Render Bugs:** `0` TAA motion-ghosting smears on swinging blades/limbs, accurate real-time skinned shadows matching every limb/wing/cape, `0` wgpu validation errors, **60+ FPS** at 1920×1200 High on AC.
  4. **AAA Fluidity Bar:** Orchestrator visually audits **10+ close-up key-pose inspection stills** (shoulder raise, wrist twist, two-handed hilt grip, warrior mid-flip, creature wing flare, creature tail coil, parry spark clash, cape drape) AND **multi-angle 15–20 s 60 fps combat video** (`warrior_vs_creature_combat.mp4`) — automatically re-iterating until movement feels genuinely heavy, athletic, fluid, and bug-free!

---

## 3. Core Pillar B (Deep Design): Universal Composable Grammar Engine

Built alongside Pillar A so the same "Blueprint-Over-Grammar" law powers worlds, cities, interiors, materials, and props:

### 3.1 `nocturne_procgen::grammar` — Universal Architecture & Site Split-Grammar
- **`ArchitectureBlueprint` (serializable JSON/Rust data):**
  - **Massing rules:** Footprint shape (`Rect`, `LShape`, `UShape`, `Octagon`, `CourtyardRing`), floor count (`1..40`), per-tier setbacks/cantilevers, structural bays, roof grammar (`Pitched`, `FlatParapet`, `VaultedGothic`, `Dome`, `SteppedZiggurat`, `HelipadGreeble`, `RuinedBroken`).
  - **Facade Split Grammar (CGA-inspired):** Splits every exterior wall horizontally (ground podium / mid-stories / crown cornice) and vertically (corner piers / repeating bays), inserting arbitrary parameterized apertures (`RecessedWindow`, `CurtainGlassGrid`, `PointedGothicArch`, `ReinforcedBunkerSlit`, `NeonBillboard`, `Balcony`, `ExteriorPipeRun`, `SkybridgePort`).
  - **Circulation & Interior Grammar:** Generates enterable interior volumes with stairs/ramps/elevator shafts, sliding/hinged doors (`DoorSpec` with fixed jamb clearance!), furniture/prop scatter zones, auto `shelter_boxes` (weather dry exclusion), auto `acoustic_portals` (spatial audio), and Rapier colliders.
- **`SiteBlueprint` (Universal Layout Engine):**
  - Street/corridor topologies: `OrganicCurved`, `UrbanGrid`, `RadialPlaza`, `TerracedHillside`, `MultiLevelSkyway`, `InteriorDungeonGraph`.
  - Automatically grades foundations into any `height_fn` (`0` floating corners), places street/corridor props (neon pylons, lanterns, barriers, conduits, bollards), and exports unified world metadata.

### 3.2 `nocturne_procgen::texgen::graph` — Composable Material Blueprint Graph
- Replaces closed hardcoded material functions with a composable node/layer stack (`MaterialBlueprint`):
  - **Pattern Generators:** `PanelGrid` (sci-fi hulls, concrete slabs, window mullions), `MasonryBond` (brick, ashlar, dry stone), `VoronoiCells` (cobbles, scales, alien chitin), `FibrousGrain` (wood, brushed metal, fabric), `StriatedRock`, `HexGrid`, `EmissiveWindowGrid` (randomized lit/unlit interior rooms + neon trim!).
  - **Modifiers:** `DomainWarp`, `EdgeWear` (exposes metallic edges!), `CavityGrime`, `VerticalStreaks` (rain/rust/moss drips), `MicroRoughnessNoise`, `ColorPaletteRemap`.
  - **100% Backwards-Compatible:** All 24 existing W6-0c material functions remain untouched and work as convenience wrappers!

### 3.3 Pillar B Proof — 3 Radically Different Worlds From ONE Grammar Engine
To prove zero genre lock-in, **one single grammar engine** generates and renders three completely different AAA scenes (purely from 3 different JSON/Rust blueprints — zero special-case renderer code!):
1. **Rainy Neon Cyberpunk Megablock (Night):** Multi-tier high-rises with emissive window grids, elevated skybridges, holographic/neon signage, rain-slicked `wet_asphalt` streets with SSR neon reflections & raindrop ripples, street bollards & steam vents.
2. **Modern Tactical Concrete Compound (Day — *Project IGI* style):** Poured-concrete HQ & barracks, watchtower, chain-link perimeter, shipping containers, marked asphalt courtyard, enterable interiors with working doors/stairs.
3. **Ruined Gothic Courtyard Arena (Storm/Dusk — *Elden Ring* style):** Pointed-arch colonnades, broken stone ribs, weathered flagstones, warm braziers & tattered `nocturne_cloth` banners — **doubling directly as the combat arena for Pillar A's Warrior vs Creature battle!**

---

## 4. Full Wave 7 Phased Execution Roadmap (For Later Implementation)

| Phase | Scope | Key Deliverables & Gates |
|---|---|---|
| **Phase 7.0 — W6-8 Ergonomics & Hygiene (Quick Prep)** | Fix every API friction point surfaced by W6-8's `FRICTION_REPORT.md` | `WorldEnvironmentSnapshot::to_render_weather()` bridge; unify `WeatherPreset` & disambiguate `ImpactReport`; expand `nocturne::prelude`; fix `DoorSpec` jamb offset + document `JointDesc::Revolute` limits; sync crate READMEs. |
| **Phase 7.1 — Core Foundation (Parallel)** | **(A1)** `nocturne_asset` GLB skins/clips + `nocturne_render` GPU **Dual-Quaternion Skinning** + skinned shadows & exact motion vectors;<br/>**(A2)** `nocturne_rig` (Geodesic Voxel Binding, rigid-plate locking, twist bones, 12-pose Deformation Stress QA);<br/>**(B1)** `nocturne_procgen::texgen::graph` Composable Material Blueprints + `grammar` Universal Architecture/Site Split-Grammar. | Skinned mesh GPU parity + 0 TAA ghosting + `< 0.6 ms` GPU; 0-bug Deformation Stress QA on test biped & quadruped; 3-genre material & building grammar tests passing. |
| **Phase 7.2 — Motion, Models & Multi-Genre Worlds (Parallel)** | **(A3)** `nocturne_anim` (Inertialization, blend spaces, 2-bone foot/weapon IK, FABRIK, spring chains, `AnimNotify` bus, swept blade hitboxes, blade trail VFX, Biomechanical Skill Compiler + CC0 mocap retargeter);<br/>**(A4)** Blender 5.3 Universal Anatomy Grammar authoring the **Elden Ring-inspired Warrior** & **Abyssal Stag-Wyvern Creature** (`2K` baked PBR + quad joint loops + Mesh QA);<br/>**(B2)** 3-World Grammar Showcase (**Cyberpunk Neon Megablock**, **Tactical Concrete Compound**, **Gothic Courtyard Arena**). | All 3 worlds audited at AAA bar; Warrior & Creature pass Mesh QA + 12-Pose Deformation Stress QA with 0 bugs. |
| **Phase 7.3 — The Combat Proof Showcase & Auto-Iteration Gate** | Assemble **Warrior vs Complex Creature** in the Gothic Courtyard Arena: live skills, root-motion combos, dodge rolls, parry/riposte, creature claw/tail/wing-pounce skills, `nocturne_cloth` cape/banners, hit-stop, blade trails, sparks, spatial audio! | **HARD APPROVAL GATE:** Audit 10+ close-up anatomy/joint stills + 15–20 s 60 fps combat video; auto-iterate relentlessly until movement is genuinely AAA fluid with **0 mesh bugs, 0 clipping bugs, 0 foot slide, 0 TAA ghosting, 60+ FPS**. |
| **Phase 7.4 — Remaining Wave 7 Systems (Unlocks 3-Genre Slices)** | **(C1)** `EnvironmentMode::Space` (zero-atmo starfield/nebula/planets) + 6-DOF quaternion flight rig;<br/>**(C2)** Combat/RPG & Stealth primitives (3rd-person lock-on cam, stamina/poise/status/inventory/dialogue, AI security cameras/alarms/squad alerts, `DetourCrowd`);<br/>**(C3)** Versioned save/load, scripting/hot-reload & `egui` live scene/blueprint inspector. | All systems verified headless & visually; zero regressions on `/data/kestrel-range`. |
| **Post-Wave-7 Milestone** | **3 Playable Vertical-Slice Prototypes** strictly on `nocturne` public API: (1) *Project IGI* Tactical Stealth FPS, (2) *6-DOF Space Battle*, (3) *Elden Ring*-style Action RPG! | Every rough edge exposed by all 3 genres fixed back into Nocturne. |

---

## 5. Locked Design Decisions (Approved by Owner)

1. **Creature archetype for the combat proof — LOCKED:** **Quadruped winged Stag-Wyvern / Abyssal Beast** (4 digitigrade legs + articulated wings + 8-bone whip tail + snapping jaw) fighting the *Elden Ring*-inspired Armored Warrior in the ruined Gothic courtyard arena.
2. **Model & Rig Creation Strategy — LOCKED:** Hybrid **Local + Colab GPU Forge** — local headless Blender 5.3 Universal Anatomy Grammar + pure-Rust `nocturne_rig` (Geodesic Voxel Binding + rigid-plate locking) paired with optional Colab GPU notebooks (Hunyuan3D-2 / TRELLIS / PartCrafter sculpting, UniRig neural auto-rigging) feeding the mandatory local Blender retopology/2K bake + Mesh QA + 12-Pose Deformation Stress QA gate. Runtime stays 100% local Rust + wgpu at 60+ FPS.
3. **Motion Authoring Strategy — LOCKED:** Hybrid **Biomechanical Skill Compiler + IK Refinery** (`0.0 cm` foot slide, `< 1 mm` two-handed sword hilt lock, anatomical joint limits, Inertialization) combined with optional Colab (AnyTop / MoMask) & CC0 humanoid mocap seeds.
