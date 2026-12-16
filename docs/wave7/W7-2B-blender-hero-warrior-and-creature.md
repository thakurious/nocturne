# W7-2B: High-Detail Hero Models — Elden Ring-Inspired Warrior & Complex Boss Creature (Blender 5.3 Pipeline)

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `tools/character_forge/**` (new headless Blender 5.3 Python scripts & `AnatomyBlueprint` JSON definitions)
  - Output assets & inspection renders in `/data/nocturne-scratch/w7-models/`
- **DO NOT touch:** `Cargo.toml`, `Cargo.lock`, `crates/**`, `docs/**`, or `/data/kestrel-range/**`.
- **Rules:** Headless `nice -n 10 blender --background --python ...` (CPU/Mesa-safe rendering), deterministic from seed, zero external copyrighted/ripped assets, 0 non-manifold edges, 0 inverted normals, strict FromSoftware AAA silhouette & anatomical proportions (ZERO blocky/Minecraft/robot-cylinder look!).

---

## 1. Objective & AAA Quality Bar

Author TWO genuinely jaw-dropping, dark-fantasy game-ready rigged `.glb` hero characters using our **Universal Anatomy Grammar in Blender 5.3.0** (`tools/character_forge/`), targeting an *Elden Ring* / *Dark Souls 3* dark-fantasy silhouette, material craft, and clean deformation topology:

1. **Armored Warrior ("Ashen Vanguard")** — `/data/nocturne-scratch/w7-models/ashen_vanguard.glb` (+ separate `/data/nocturne-scratch/w7-models/ashen_vanguard_sword.glb` and `/data/nocturne-scratch/w7-models/ashen_vanguard_cloak.glb` for `nocturne_cloth`!)
2. **Complex Enemy Boss Creature ("Abyssal Stag-Wyvern")** — `/data/nocturne-scratch/w7-models/abyssal_wyvern.glb`

**HARD VISUAL BAR — NO CHEAP PRIMITIVES:**
- Every organic body part (torso, arms, thighs, digitigrade legs, neck, jaw, wings, tail) MUST be sculpted with **Subdivision Surface + organic anatomical cross-section lofting (muscular taper, clavicle/ribcage curvature, deltoid/bicep/forearm contour, haunch muscles, rib ridges)** — NEVER naked boxes or straight cylinders!
- Every armor plate (helm, visor, gorget, fluted cuirass, lamellar layered pauldrons, couters, vambraces, gauntlets, faulds/tassets, poleyns, greaves, sabatons) MUST have **Subdivision + Solidify + Bevel + sculpted fluted ridges + raised brass/aged-gold trim borders**!
- Every mesh MUST have **baked / procedural high-res 1024×1024 or 2048×2048 PBR textures** (sRGB Albedo with edge wear/darkened recesses/patina, tangent-space Normal map with hammered metal grain / chainmail rings / cracked obsidian scales / leathery wing veins, and ORM map with AO + roughness variation + metallic!).

---

## 2. Exact Asset Specifications

### 2.1 Fighter 1 — "Ashen Vanguard" (Armored Dark-Fantasy Warrior)
- **Scale & Orientation:** Height `1.88 m` standing on `y = 0`, facing `+Z` (glTF standard right-handed `+Y` up, matching Nocturne), subtle athletic combat A-pose (`arms ~35° down`, knees slightly soft).
- **Triangle Budget:** `16,000 – 34,000` triangles total, clean quad-flow with **≥ 3 concentric edge loops** at shoulders, elbows, wrists, hips, knees, ankles, waist, and neck.
- **Visual Silhouette Details:**
  - **Helm:** Pointed Gothic armet/sallet visor helm with central ridge crest, recessed darkened visor slit + breath vents, cheek guards, brass brow fillet, and a flowing horsehair/cloth crest plume!
  - **Torso & Armor:** Layered gorget collar, contoured fluted dark-steel breastplate & backplate with subtle etched filigree & battle dents over a dark woven-steel chainmail hauberk, wide leather waist belt with weathered brass buckle and overlapping articulated steel tasset plates + dark quilted gambeson skirt!
  - **Arms:** Layered 3-lame curved asymmetrical shoulder pauldrons (larger ridged left pauldron for combat silhouette!), chainmail under-sleeves, articulated elbow couters, fluted vambraces, plated gauntlets with curved grip-ready fingers!
  - **Legs:** Quilted/mail thigh cuisses, sculpted knee poleyns with side wings, tapered steel greaves, armored sabaton boots with clear ground soles at `y = 0.000`.
  - **Cloak (`ashen_vanguard_cloak.glb`):** Separate clean grid/tattered-hem dark crimson-charcoal cloth mesh (`~18×24` subdivided quad grid) anchored to left/right shoulder clasp positions so `nocturne_cloth` simulates it live!
  - **Greatsword (`ashen_vanguard_sword.glb`):** `1.78 m` dark-fantasy claymore/greatsword — tapered double-edged blade with deep central fuller groove, notched ricasso, swept Gothic steel crossguard with brass inlay, leather-cord-wrapped two-handed grip (`0.38 m` long), and faceted steel pommel; includes exact socket transforms (`grip_primary`, `grip_secondary`, `blade_base`, `blade_tip`)!
- **Armature (~56–62 bones exported in `.glb`):**
  - `pelvis`, `spine_01`, `spine_02`, `chest`, `neck`, `head`, `plume_01..03`,
  - `clavicle_l/r`, `upper_arm_l/r`, `upper_arm_twist_l/r`, `forearm_l/r`, `forearm_twist_l/r`, `hand_l/r`, `fingers_l/r`,
  - `thigh_l/r`, `thigh_twist_l/r`, `shin_l/r`, `foot_l/r`, `toe_l/r`,
  - Socket child empties (`extras.nocturne_socket = true`): `hand_r_grip`, `hand_l_grip`, `back_sheath`, `cape_pin_l`, `cape_pin_r`.
- **CRITICAL RIGGING RULE:**
  - **Rigid armor plates** (helm, cuirass, pauldrons, couters, vambraces, greaves, sabatons) MUST be weighted **`1.0` strictly to their single parent bone** (zero rubber-stretching metal!).
  - **Organic / soft under-layers** (chainmail sleeves/hauberk, gambeson, leather joints) get smooth multi-bone weights normalized to `1.0` (max 4 influences, zero cross-thigh or armpit leakage!).

### 2.2 Fighter 2 — "Abyssal Stag-Wyvern" (Complex Multi-Limbed Boss Creature)
- **Scale & Orientation:** Shoulder height `~2.35 m`, head/antler crown reaching `~3.4 m`, nose-to-tail length `~6.8 m`, wingspan `~6.4 m` unfolded, standing solidly on all 4 digitigrade feet at `y = 0`, facing `+Z`.
- **Triangle Budget:** `20,000 – 38,000` triangles total, clean anatomical quad loops around every limb, neck, wing, and tail joint.
- **Visual Silhouette Details:**
  - **Head & Crown:** Angular draconic/lupine predatory skull with ridged brow, glowing amber-ember eyes (subtle emissive eye sockets!), hinged lower jaw with rows of sculpted ivory fangs, and a dramatic **gnarled branching obsidian-bone antler crown** sweeping backward!
  - **Body:** Deep muscular hunched chest with overlapping dark charred-obsidian dorsal spine plates running from neck to tail, lean taut predatory waist & visible rib contours, weathered ash-charcoal & dark crimson-veined hide!
  - **4 Digitigrade Legs:** Powerful sculpted shoulder blades & rear haunches, forward-angled upper limbs, reverse-angled hock/metatarsal joints, and 3-toed splayed scythe-claw paws planted flat on `y = 0`!
  - **2 Articulated Draconic Wings:** Mounted cleanly to dorsal scapulae — muscular wing-arm (`wing_shoulder -> wing_elbow -> wing_wrist`), 4 elongated splayed wing-finger spars, and taut sculpted dark translucent-looking leathery wing membranes with scalloped trailing edges and raised vein ridges!
  - **8-Segment Barbed Whip Tail:** Thick muscular tail base tapering smoothly over `3.2 m` to a wicked forked obsidian bone-blade tip with dorsal fin spikes!
- **Armature (~68–74 bones exported in `.glb`):**
  - `pelvis`, `spine_01..04`, `neck_01..03`, `head`, `jaw`,
  - Front legs: `f_scapula_l/r`, `f_upper_l/r`, `f_lower_l/r`, `f_metacarpal_l/r`, `f_paw_l/r`,
  - Rear legs: `r_hip_l/r`, `r_thigh_l/r`, `r_shin_l/r`, `r_hock_l/r`, `r_paw_l/r`,
  - Wings: `wing_shoulder_l/r`, `wing_elbow_l/r`, `wing_wrist_l/r`, `wing_finger_1..3_l/r`,
  - Tail: `tail_01..08`,
  - Sockets: `mouth_vfx`, `claw_l_tip`, `claw_r_tip`, `tail_tip`.
- **CRITICAL RIGGING RULE:**
  - Smooth organic weights across hide, limbs, wings, and tail (max 4 influences per vertex, normalized to `1.0`); rigid `1.0` binding on skull horns/antlers, fangs, claws, and dorsal obsidian spine plates so bony armor never squashes!

---

## 3. Automated QA & Multi-Angle Verification Deliverables

Write a self-contained Blender QA + export runner `tools/character_forge/build_heroes.py` (plus modular `anatomy_grammar.py`, `warrior_builder.py`, `wyvern_builder.py`, `bake_pbr.py`, `mesh_qa.py`) that:
1. Generates both heroes + sword + cloak, runs **automated Blender Mesh QA** (asserts `0` non-manifold edges, `0` degenerate zero-area faces, `0` inverted normals, valid UVs, all weights sum to `1.0 ± 1e-4`, max 4 influences per vertex, feet planted at `y = 0.00 ± 0.01 m`), and exports clean glTF 2.0 `.glb` files into `/data/nocturne-scratch/w7-models/`.
2. Renders **4 crisp `1280×800` inspection sheets** (using Cycles CPU with clean studio 3-point + dramatic rim lighting, `nice -n 10`, ~32–48 samples with denoiser so textures & silhouettes read razor-sharp!) into `/data/nocturne-scratch/w7-models/`:
   - `warrior_turnaround.png` (front / 3/4 / side / back composite of Armored Warrior holding greatsword + cloak)
   - `warrior_closeup_armor.png` (tight close-up of helm, layered pauldrons, fluted cuirass, gauntlet grip & etched sword)
   - `creature_turnaround.png` (front-3/4 / side / rear-3/4 / top composite of Abyssal Stag-Wyvern showing full wingspan, antler crown, digitigrade stance & barbed tail)
   - `creature_closeup_head_wing.png` (tight close-up of horned skull, fanged jaw, obsidian dorsal plates & veined wing structure)
3. Verifies round-trip import into Nocturne via a small quick check (`cargo test --release -p nocturne_asset` or one-liner check verifying `nocturne_asset::load_glb_file` loads `ashen_vanguard.glb`, `ashen_vanguard_sword.glb`, `ashen_vanguard_cloak.glb`, and `abyssal_wyvern.glb` with **0 errors**, non-empty `skins`, `joints`, `skin_data`, `inverse_bind`, and PBR textures!).
4. Writes `/data/nocturne-scratch/w7-models/HERO_QA_REPORT.json` with exact vertex/triangle/bone/socket counts, bounding boxes, weight-sum checks, and texture resolutions for all 4 `.glb` files.
