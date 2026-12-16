# W5-10c — Film-Grade 24-Hour Lighting Calibration (Interior Mood, Night Lanterns, Dawn Grass & Clean Wall Normals)

## Visual Audit Findings on W5-10b (`w5-10b`)
Visual audit of all 16 captures across `06:30`, `12:00`, `17:30`, and `23:00` identified 5 exact lighting/shading flaws to calibrate before closing Wave 5:

1. **Night interior (`t2300/cottage_interior`) over-exposed & flat ("office floodlight effect"):**
   - A floating ceiling spotlight at `y = 2.75 m` (`intensity 0.72`, `radius 11 m`) plus a `9 m` unshadowed hearth point light flooded the entire room evenly (`luma8 = 135.6`), clipped hearth embers to pure white, erased shadows behind the fireplace jambs, and bled through the stone wall onto the outdoor grass outside the window.
2. **Night exterior (`t2300/village_exterior`) lanterns clipped cobbles & plaster to chalk-white:**
   - Street lanterns stacked `4.5` point + `6.5` spot (`11.0` total intensity!) and porch lights stacked `1.4` point right against plaster walls, blowing out cobblestones and eaves to paper-white while forest silhouettes sat near pure black.
3. **Daytime interior (`t1200/cottage_interior`) wooden floor crushed near black (`luma8 = 14.3`):**
   - Dark plank albedo + aggressive thin-wall crush + only 2 GI settle bounces starved the sunlit room of soft cool sky-blue window bounce across the floorboards.
4. **Diagonal X-shaped facet crease on the left interior plaster wall (`t1730/cottage_interior`):**
   - Averaged/interpolated normals or UV seam discontinuity across the interior plaster wall triangles in `arch.rs` and/or overly strong coarse plaster normal bump.
5. **Dawn (`t0630/village_exterior`) grass bleached silver-white on the right hillside:**
   - Grazing sunrise angle (`sun_l.y < 0.25`) stacked specular sheen + `0.65` backlight into pale silver washout instead of rich golden-amber morning light.

## Owned Files (STRICTLY DISJOINT from W5-11a & W5-11b — ONLY modify these 5 files in `/data/nocturne`)
- `crates/nocturne_procgen/src/arch.rs`
- `crates/nocturne_render/src/gi.rs`
- `crates/nocturne_render/src/shaders/ambient.wgsl`
- `crates/nocturne_render/src/shaders/grass.wgsl`
- `tools/lab/src/terrainscene.rs`

Do NOT touch `Cargo.toml`, `crates/nocturne_ai`, `crates/nocturne_world`, `crates/nocturne`, `tools/cli`, `settings.rs`, or `docs/WAVE5.md`. Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.

## Exact Calibration Spec

### 1. Crisp Flat Architectural Wall Normals (`crates/nocturne_procgen/src/arch.rs`)
- Audit `build_cottage` plaster wall panels (especially interior faces around the doorway, fireplace wall, and side walls):
  - Guarantee **flat per-face normals** (separate vertices per planar face, zero normal averaging across 90° corners or around window/door cutouts, consistent outward/inward winding, and clean planar metre-scale UVs so normal maps never crease diagonally across quads!).
  - Keep all existing `arch.rs` unit tests passing (and add a check verifying plaster wall normals are axis-aligned unit vectors on flat wall faces).

### 2. Multi-Bounce Sky Fill Inside Rooms Without Sun Leaks (`crates/nocturne_render/src/gi.rs` + `ambient.wgsl`)
- In `gi.rs`:
  - Increase initial post-trace bounce settle count from `2` to **`3`** (`c.settle = 3`) so noon sky & window light propagates cleanly through 3 bounces onto cottage floors and ceilings.
- In `ambient.wgsl`:
  - Keep the DDGI `.a` thin-wall leak guard active against solid-wall sun leaks, **while** softening the minimum visibility floor for valid probes on the same side of a surface (`crush` capped at `0.86` instead of `0.92`, and smooth `back_w` exponent `1.35` instead of `1.6`) so valid interior probes smoothly distribute soft cool sky bounce across wooden floorboards without leaking bright noon sun through solid walls!

### 3. Natural Golden Sunrise Grass (`crates/nocturne_render/src/shaders/grass.wgsl`)
- Attenuate grazing white specular sheen smoothly at low sun elevations:
  - `let sun_elev_fade = smoothstep(0.06, 0.34, sun_l.y);`
  - Multiply `spec` by `(0.22 + 0.78 * sun_elev_fade)` and warm its tint at low sun (`mix(vec3f(1.0, 0.76, 0.42), vec3f(1.0, 0.98, 0.86), sun_elev_fade)`).
- Refine `backlight`: lower multiplier from `0.65` to **`0.38`**, use `pow(clamp(dot(v, -sun_l), 0.0, 1.0), 2.8)`, and warm low-sun translucency (`mix(vec3f(1.0, 0.72, 0.28), vec3f(1.0, 0.90, 0.60), sun_elev_fade)`) so dawn grass glows **rich warm golden-green**, NEVER bleached pale silver-white!

### 4. Realistic Night Interior, Downward Amber Lanterns & Time-of-Day Lamp Control (`tools/lab/src/terrainscene.rs`)
- **Remove the fake floating ceiling floodlight** in Cottage A (`spot_pos = (0, 2.75, -1.4)`).
- **Realistic cozy firelit hearth (`ci == 0` hero cottage + cottages B/C):**
  - Place a **shadow-casting warm firelight `Light::spot { casts_shadow: true }`** right inside the hearth firebox (slightly in front of the embers, e.g. `hearth_local_pos + Vec3::new(0.0, 0.18, 0.15)` aimed gently out and slightly up across the wooden floorboards into the room, `inner = 0.55`, `outer = 1.22`, color **`[1.0, 0.44, 0.13]`**, intensity **`0.55`**, radius **`5.2 m`**) — casting genuine crisp shadows off the stone fireplace jambs and leaving far corners & upper rafters moody and atmospheric!
  - Pair it with a **tight-radius local hearth ember `Light::point`** (`hearth_world`, color **`[1.0, 0.36, 0.09]`**, intensity **`0.18`**, radius **`2.8 m`** — NEVER bleeds through the 0.35 m stone walls onto outdoor grass!).
  - Lower `hearth_ember` material emissive from overly bright white-clipping to a rich glowing orange-amber (`emissive: [2.8, 0.85, 0.16]`) so fire logs visibly glow hot orange instead of flat white!
  - Scale hearth `VillageGiLamp` intensity to subtle warm indoor bounce (`[0.065, 0.028, 0.008]`, `radius: 5.0`) so night interior walls glow warmly near the hearth and fall off cleanly into deep dark corners!
- **Realistic downward amber street & porch lanterns (NO white-clipped cobbles or plaster!):**
  - **Street lanterns (5 along cobble lane):**
    - Replace the harsh `4.5` point + `6.5` spot stack with:
      - Primary **downward amber cone `Light::spot`** (`light_world + Vec3::new(0.0, -0.08, 0.0)`, `Vec3::NEG_Y`, `inner = 0.48`, `outer = 0.96`, color **`[1.0, 0.56, 0.20]`**, intensity **`1.65`**, radius **`10.5 m`**, `casts_shadow = true` on the 3 central lanterns so lantern pools stay rich amber and textured on the cobblestones without blowing out to white!).
      - Subtle local lantern-glass fill `Light::point` (`light_world`, `[1.0, 0.52, 0.18]`, intensity **`0.22`**, radius **`4.5 m`**) so the wrought-iron cage glows gently without washing out the eaves.
      - Street lantern `VillageGiLamp`: `[0.16, 0.085, 0.030]`, `radius: 8.5`.
  - **Porch lanterns (mounted beside each cottage doorway):**
    - Use a gentle downward-angled `Light::spot` (or tight `Light::point` with intensity **`0.26`**, radius **`4.2 m`**, color **`[1.0, 0.52, 0.16]`**, `VillageGiLamp` `[0.045, 0.022, 0.008]`, `radius: 4.5`) so cottage plaster keeps rich warm texture instead of clipping solid white!
  - **Time-of-day lamp switching in `Village::render_lights`:**
    - Pass `self.time_of_day` into `render_lights`: exterior street & porch lanterns smoothly turn ON at dusk/night/dawn (`1.0` for `t < 6.0 || t > 18.5`, smooth ramp `0.25..1.0` across dawn/dusk, `0.0` at bright midday `8.0..16.5`!), while cottage hearths stay lit (`0.45` daytime warm embers, `1.0` cozy night fire!).
  - **Slightly warmer readable interior wood floorboards & gentler plaster micro-bump:**
    - Ensure cottage interior timber floor material has grounded readable warm oak albedo (not near-black) and plaster normal strength is subtle and smooth (no blotchy high-contrast noise!).
  - **Check night sky/moonlight readability (`t2300`):**
    - In `terrainscene::frame`, `Environment::at_time(self.time_of_day)` supplies physical moonlight; confirm at `23:00` the cool blue-silver moonlit hillside & forest silhouettes contrast clearly against the warm amber (`2400K`) village lanterns (not crushed black forest + blazing white cobbles!).

## Acceptance Criteria
1. **A1 (Zero-warning tests + docs):**
   - `flock /data/nocturne/target/gpu.lock nice -n 10 cargo test --release -p nocturne_procgen -p nocturne_render -p nocturne_lab` — 100% pass, **0 warnings**.
   - `nice -n 10 python3 tools/check_docs.py` — exit 0.
2. **A2 (Calibrated 24-Hour Captures — 0 wgpu errors):**
   Capture `village_exterior,village_lane,cottage_interior,forest_canopy` at `1280x800` High (`--converge 10`) into `/data/nocturne-scratch/w5-10c/{t0630,t1200,t1730,t2300}/`:
   - Report mean `luma8` AND `p99` / bright-clipped (`>245`) pixel fraction for `village_exterior` and `cottage_interior` at `12:00` and `23:00`:
     - **`t1200/cottage_interior`:** readable shaded interior (`luma8` roughly `22..55`, NOT crushed `<15` and still clearly darker than bright `t1200/village_exterior`!).
     - **`t2300/cottage_interior`:** cozy moody firelight (`luma8` roughly `35..85`, NOT `135.6` studio floodlight! `< 1.5%` clipped white pixels!).
     - **`t2300/village_exterior`:** warm amber pools with `< 1.0%` clipped white pixels on cobbles/plaster!
   - Confirm **0 wgpu validation errors**.
