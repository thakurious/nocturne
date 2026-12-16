# W7-2C-v2: AAA Overhaul of Both Full 500×500 m Walkable Cities (Cyberpunk 2077 Vibe + Elden Ring Leyndell Vibe)

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `crates/nocturne_procgen/src/grammar/**`
  - `crates/nocturne_procgen/src/texgen/graph.rs`
  - `crates/nocturne_procgen/tests/grammar_city_tests.rs`
  - `crates/nocturne_procgen/examples/cities_500m_showcase.rs`
- **DO NOT touch:** `Cargo.toml`, `Cargo.lock`, `crates/nocturne_anim/**`, `crates/nocturne_rig/**`, `crates/nocturne_render/**`, `tools/character_forge/**`, `docs/**`, or `/data/kestrel-range/**`. (`nocturne_asset` is already wired in `crates/nocturne_procgen/Cargo.toml` `[dev-dependencies]` so you can load real `.glb` trees!).
- **Rules:** `0` compiler warnings, `0` `unsafe`, `0` wgpu validation errors, deterministic, `nice -n 10` on all commands, wrap EVERY GPU run with `flock /data/nocturne/target/gpu.lock nice -n 10 ...`.

---

## 1. Honest Diagnosis of Why v1 Was Rejected (Fix EVERY Single Flaw!)

Visual inspection of v1's 4 previews revealed 6 fatal defects that made both cities look like "scattered toy boxes on an empty flat plane":
1. **Sparse empty desert plane (85% empty ground!):** Only 159 tiny isolated buildings across `500×500 m` left massive empty fields between buildings instead of real wall-to-wall urban street canyons and medieval wards.
2. **Floating geometry:** Cyberpunk skybridges hovered in mid-air connected to nothing; Fantasy Cathedral "flying buttresses" were detached vertical sticks floating beside a boxy wedding cake.
3. **Solid hot-pink/cyan neon cubes & glowing pink fence:** Cyberpunk buildings glowed 100% solid pink/cyan like disco cubes instead of dark weathered brutalist concrete/steel megastructures with selective (`25–35%`) warm/cool interior lit office windows + crisp contrasting neon signage fins & holographic billboards.
4. **Ugly lollipop sphere trees:** Primitive green/orange spheres on sticks ruined the Fantasy Kingdom silhouette — real `.glb` oak/beech/pine trees already exist in `/data/nocturne/assets/plants/`!
5. **Flat beige plane in Fantasy Kingdom:** Zero terraced verticality, zero dense medieval townhouses flanking the grand avenue, knee-high curb lines across an empty desert.
6. **Over-bright pink rain sticks in Cyberpunk street view:** Close local magenta lights hit rain particles too hard right in front of the camera.

---

## 2. Mandatory AAA Architectural Overhaul (Both Cities Driven by ONE Universal Grammar Engine!)

### 2.1 Dense Continuous Urban Fabric (`450–800` Buildings per 500×500 m City!)
Upgrade `src/grammar/city.rs`, `building.rs`, `facade.rs`, `props.rs`, and `presets.rs` so BOTH 500×500 m cities pack **real wall-to-wall urban blocks** (`60–75%` lot coverage along streets, leaving crisp `12–16 m` main boulevards, `7–9 m` side streets, `3.5–4.5 m` alleys, and enclosed framed plazas — **ZERO vast empty fields inside the city!**):
- Use **modular GPU-instanced kit meshes** (`~60–90` richly detailed building/block/prop kit variants instanced across `450–800` building slots + `2,500–4,500` micro-detail street instances) so draw batches stay **`< 180`**, visible tris stay **`< 2.5 M`**, generation stays **`< 2.5 s`**, and `1920×1200` High holds strong real-time FPS!
- Every building along a street sits flush against the sidewalk edge (`0.2–1.2 m` setback max!) so looking down ANY avenue or alley creates **dramatic canyon framing**!

### 2.2 City A — 500×500 m Sci-Fi Cyberpunk Metropolis ("Neo-Kestrel" — *Cyberpunk 2077* Vibe)
- **Dark Grounded Architecture (NO disco-cube buildings!):**
  - Primary facades: **dark charcoal brutalist poured concrete, weathered dark brushed titanium/gunmetal steel panels, ribbed structural exoskeleton columns, recessed dark glass curtain walls**.
  - **Realistic `EmissiveWindowGrid`:** ONLY **`25–38%`** of window panes lit (varied realistic warm office tungsten, pale teal, cool white, occasional dim cyan — NEVER 100% solid neon pink blocks!). Set building wall `emissive` modest (`0.35–0.75`) so buildings read as **solid heavy dark metal & concrete** with crisp glowing window cutouts!
  - **Vivid Exterior Neon & Holographic Layer (Where the Cyberpunk Pop Comes From!):**
    - Vertical projecting **neon sign blades & kanji/cyber-glyph lightboxes** mounted on dark steel brackets cantilevered `1.5–3.0 m` out over sidewalks!
    - Large **rooftop & mid-facade holographic billboards** (cyan, magenta, electric amber, vermilion) with crisp dark steel truss frames!
    - **Recessed glowing ground-level shopfronts** (`height = 4.2 m`) with overhangs/rain-awnings, illuminated storefront glass, vending kiosks, ramen/cyber-bar stalls, bollards, traffic barriers, steam grates, and **parked sleek angular cyberpunk vehicles** lined along curb lanes!
- **ZERO Floating Skybridges — Real Grounded Multi-Level Verticality:**
  - Elevated **monorail/highway viaducts** (`y = 10 m`) running continuously down the main avenues supported on **massive chamfered concrete T-piers planted solidly into the road median every 24 m**!
  - **Anchored enclosed pedestrian skybridges** (`y = 16 m` & `28 m`) spanning *strictly* from building wall A into opposing building wall B (extending `1.5 m` INTO both facades with steel support trusses — **0 floating gaps!**).
  - Overhead **catenary power cables & industrial conduit pipes** spanning across tight side alleys!
- **Perimeter & Atmosphere:**
  - Replace the pink glowing fence with massive **dark concrete industrial megawalls, highway embankments & distant silhouette stacks** fading naturally into brooding cyan-slate night rain mist!
  - **Wet Rain-Slicked Boulevard:** Dark `wet_asphalt` with crisp painted yellow double-centerlines, white dashed lane lines, zebra crosswalks at intersections, raised chamfered concrete sidewalks (`0.22 m` curb), metal storm drains, raindrop-rippled puddles reflecting neon storefront & streetlamp lights!
  - **Subtle Atmospheric Rain:** Use `WeatherState::from_params(0.45, 0.0, 0.92, 0.72, 0.0)` (moderate gossamer rain with rich wet puddles; avoid placing bright magenta point lights within `3 m` of the camera eye so rain streaks stay fine silver-cyan instead of thick pink rods!).

### 2.3 City B — 500×500 m Ancient Fantasy Kingdom ("Aurelia" — *Elden Ring* Leyndell / Stormveil Vibe)
- **Dramatic 3-Tier Terraced Elevation (ZERO flat beige plane!):**
  - Sculpt a true royal hillside height function:
    - **Upper Royal Acropolis (`r < 85 m`):** elevated **`+22 m`** plateau crowned by the Grand Gothic Cathedral & Royal Keep!
    - **Middle Noble Terrace (`85 m .. 165 m`):** elevated **`+10 m`** ring with grand cobbled boulevards, ornate 3–4 story stone-and-timber Noble townhouses, cloistered colonnades, and the Royal Fountain Market Plaza!
    - **Lower Artisan & Gatehouse Ward (`165 m .. 240 m`):** **`0..+4 m`** dense walled medieval city surrounded by massive **crenellated stone curtain walls (`11 m` tall), corner drum bastions & fortified twin-tower gatehouse**!
  - Connect tiers with **massive arched stone retaining walls, buttressed cliff masonry**, and **monumental 14 m-wide grand stepped stone stairways** lined with glowing iron braziers, carved stone balustrades, and tall crimson-and-gold banners!
- **True Cruciform Gothic Cathedral (ZERO floating sticks or witch-hat boxes!):**
  - Long vaulted **nave + transept arms + semicircular apse**, recessed Gothic pointed-arch entrance portal, sculpted **stained/rose window facade**, **twin square Gothic bell towers** crowned with pinnacles & steep ribbed spires, central crossing spire (`72 m`), and **grounded flying buttresses** whose outer stone piers plant **solidly into the ground foundation** and arch cleanly into the upper clerestory wall!
- **Wall-to-Wall Medieval Urban Fabric:**
  - Tightly packed **2- to 4-story gabled stone-and-half-timber townhouses** with overhanging upper jetties, exposed timber bracing, recessed mullioned windows glowing warmly inside, steep slate & weathered gold-tile roofs, dormers, stone chimneys, and **arched stone sky-passages spanning right across narrow cobbled alleys**!
  - **Rich Street-Level Storytelling:** Chamfered ashlar flagstones with mossy mortar joints, busy market squares packed with timber stalls, colorful crimson/gold/indigo draped fabric awnings, wooden carts, oak barrels, stacked crates, ornate multi-tier carved stone fountain, hanging wrought-iron lanterns, glowing amber braziers, and tall fluttering royal banners!
  - **REAL Imported `.glb` Trees (ZERO lollipop spheres!):** Load real oak, beech, and pine `.glb` models from `/data/nocturne/assets/plants/` (`english-oak/english-oak-42.glb`, `european-beech/european-beech-53.glb`, `scots-pine/scots-pine-101.glb`) via `nocturne_asset::load_glb_file` in `cities_500m_showcase.rs` and place them cleanly in courtyard gardens, parks, avenues, and outside the curtain wall!
  - **Golden-Hour Atmosphere:** Warm late-afternoon sun (`time_of_day = 17.05`), long dramatic architectural shadows across tight medieval streets, golden volumetric sun shafts cutting past spires & arches, warm glowing braziers & interior hearths!

---

## 3. Required Captures & Walkable Tour Videos (`/data/nocturne-scratch/w7-cities/`)

Write **8 high-resolution (`1920×1200` High preset, TAA converged cleanly, 0 wgpu validation errors!) PNGs** + **2 walkable tour MP4 videos** (`960×600`, `240` frames = `8.0 s` each, 30 fps, H.264 `yuv420p`) + verify real `CharacterController` walkability in `PhysicsWorld` across BOTH cities:

### City A — 500×500 m Sci-Fi Cyberpunk Metropolis
1. `cyber_skyline_aerial.png` (`1920×1200`) — dramatic elevated 3/4 view across the dense 500×500 m neon skyscraper metropolis (zero empty dark plane, towering central corporate citadel, elevated viaducts, varied dark towers with selective warm/cool lit windows & neon signs).
2. `cyber_boulevard_street.png` (`1920×1200`) — eye-level (`y = 1.75 m`) canyon shot looking down the rain-slicked neon boulevard framed tightly on BOTH sides by glowing shopfronts, vertical neon signs, parked cyber-cars, vending kiosks, grounded viaduct piers & anchored skybridge overhead, puddles reflecting neon!
3. `cyber_skybridge_alley.png` (`1920×1200`) — dense narrow neon alley / elevated walkway view with overhead power conduits, glowing vertical signs, pipes, rain puddles, and multi-level verticality.
4. `cyber_interior_lobby.png` (`1920×1200`) — warm dry ground-floor cyber-lobby/bar looking out through the open doorway onto the rainy neon street (shelter boxes active!).
5. `cyberpunk_walkthrough_8s.mp4` (`960×600`, 240 frames, 30 fps, 8.0 s, H.264 `yuv420p`) — continuous smooth walkable boulevard & under-viaduct tour!

### City B — 500×500 m Ancient Fantasy Kingdom
6. `fantasy_kingdom_aerial.png` (`1920×1200`) — sweeping golden-hour aerial view of the dense 3-tier terraced 500×500 m walled kingdom rising up to the cruciform Gothic Cathedral (with real `.glb` trees, zero empty desert, zero lollipop trees!).
7. `fantasy_grand_avenue.png` (`1920×1200`) — eye-level (`y = 1.75 m`) royal avenue view framed tightly by ornate 3–4 story townhouses, stone archways, banners, real trees, and glowing braziers looking up the monumental grand stone stairway toward the towering cruciform Gothic Cathedral!
8. `fantasy_plaza_market.png` (`1920×1200`) — bustling cobbled market plaza close-up with ornate stone fountain, draped-awning stalls, barrels/carts, braziers, real trees, and dense medieval townhouses enclosing the square!
9. `fantasy_interior_hall.png` (`1920×1200`) — warm hearth-lit furnished hall looking out through an open doorway onto the dense sunlit cobbled street!
10. `fantasy_walkthrough_8s.mp4` (`960×600`, 240 frames, 30 fps, 8.0 s, H.264 `yuv420p`) — continuous smooth walkable tour from the cobbled market avenue ascending the grand stone stairs toward the Gothic Cathedral!

---

## 4. Verification Gates

- `nice -n 10 cargo test --release -p nocturne_procgen` — ALL existing + grammar tests pass, **0 warnings**, **0 `unsafe`**.
- `flock /data/nocturne/target/gpu.lock nice -n 10 cargo run --release -p nocturne_procgen --example cities_500m_showcase` — **0 wgpu validation errors**, verified Rapier walkability, exact `1920×1200` High FPS/GPU ms & draw-call telemetry for both cities, all 8 PNGs + 2 MP4s written cleanly.
- `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` exit `0`.
