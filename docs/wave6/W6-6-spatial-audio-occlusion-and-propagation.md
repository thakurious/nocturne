# W6-6: Spatial Audio Occlusion, Portal Diffraction & Acoustic Propagation

- **Workspace:** `/data/nocturne`
- **Owned files (STRICT — touch NOTHING outside this set):**
  - `crates/nocturne_audio/src/**` (add `acoustics.rs`, `occluder.rs`, `propagation.rs`; wire into `lib.rs`, `engine.rs`, `mixer.rs`, `voice.rs`, `reverb.rs` as needed while keeping 100% backwards compatibility with existing `AudioEngine` / `SoundBank` / `Kestrel` API!)
  - `crates/nocturne_audio/tests/acoustics_tests.rs` (new)
  - `crates/nocturne_audio/examples/acoustics_showcase.rs` (new)
  - `crates/nocturne_audio/README.md` (update)
- **DO NOT touch:** `Cargo.toml` (dev-deps `png` and `nocturne_physics` are already wired), `Cargo.lock`, `docs/**`, `tools/**`, or any other crate.
- **Rules:** `0` compiler warnings, `0` `unsafe`, deterministic, zero audio-thread heap allocations (all propagation queries run on control/simulation side and push smooth per-voice parameters over the existing lock-free SPSC ring!), `nice -n 10` on all commands.

---

## 1. Objective & AAA Quality Bar

Upgrade `nocturne_audio` from distance-only attenuation + manual occlusion floats into a **real-time geometric acoustic propagation engine** inspired by Steam Audio / *Hunt: Showdown* / *Counter-Strike 2* / *Ghost of Tsushima*:
- **Walk inside a cottage during a storm:** outdoor rain & thunder smoothly muffle (low-pass filter drops, gain attenuates through walls) while remaining audible through open doorways/windows — with sound direction pulling naturally toward the open doorway!
- **Gunshot or footsteps behind a wall vs around a corner:** solid stone blocks highs heavily (`> 18 dB` high-band drop, muffled bass thump transmits); open doorway bends the sound around the corner with path-length attenuation and smooth volumetric transition (zero binary on/off popping!).
- **Dynamic room-size reverb:** raycast probes estimate local enclosure openness & mean free path automatically — outdoor open field = tight dry air; small timber cottage = intimate warm short decay; vaulted stone hall = lush long reverberation tail!

---

## 2. Architecture & Required Modules

### 2.1 `src/occluder.rs` — Acoustic Materials, BVH Occluder Scene & Portal Graph
Pure Rust, zero-unsafe, fast BVH-accelerated acoustic geometry + generic trait:
- `AcousticMaterial`:
  - `transmission: [f32; 3]` (low ~250 Hz, mid ~1 kHz, high ~4 kHz transmission factors in `[0.0, 1.0]` per wall surface)
  - `absorption: [f32; 3]` (reflection absorption in `[0.0, 1.0]`)
  - `scattering: f32` (diffuse scatter fraction in `[0.0, 1.0]`)
  - Built-in presets: `Air`, `Stone`, `Concrete`, `Brick`, `Timber`, `Glass`, `Foliage`, `Fabric`, `Metal`, `Soil`, `Water`.
- `AcousticPortal`:
  - `id: u32`, `center: Vec3`, `normal: Vec3`, `half_extents: [f32; 2]` (width/2, height/2), `openness: f32` (`0.0` = closed door, `1.0` = wide open; dynamically updatable every frame when Rapier doors swing open!).
- `AcousticHit`: `t: f32`, `normal: Vec3`, `material: AcousticMaterial`, `is_portal: Option<u32>`.
- `AcousticGeometry` trait (`fn raycast_all(&self, origin: Vec3, dir: Vec3, max_dist: f32, out: &mut Vec<AcousticHit>)`) so any engine subsystem (`nocturne_physics`, `nocturne_procgen` buildings, custom scenes) can implement it directly.
- `AcousticScene`: built-in concrete implementation storing oriented boxes (`add_box`), triangles (`add_triangle_mesh`), and dynamic portals (`add_portal`, `set_portal_openness`) indexed by a flat SAH/midpoint AABB BVH (`rebuild_bvh`) for microsecond raycasts!

### 2.2 `src/propagation.rs` — Multi-Ray Volumetric Occlusion, Portal Diffraction & Room Reverb Estimator
- `PropagationConfig`:
  - `source_radius: f32` (default `0.35 m` for smooth multi-ray volumetric occlusion),
  - `occlusion_rays: usize` (default `9` — 1 center + 8 Fibonacci disk offsets perpendicular to source→listener),
  - `max_portal_hops: usize` (default `2`),
  - `reverb_rays: usize` (default `24` spherical Fibonacci rays around listener, max range `40.0 m`).
- `DirectPropagation`:
  - `visibility: f32` (`0.0` fully occluded .. `1.0` clear line of sight),
  - `transmission_bands: [f32; 3]` (effective low/mid/high energy reaching listener directly through walls),
  - `diffraction_gain: f32` (energy arriving via shortest open portal path(s) `source -> portal -> listener`, attenuated by total path length + corner diffraction angle loss),
  - `combined_gain: f32`,
  - `lowpass_hz: f32` (frequency-aware cutoff mapping `[300 Hz .. 20000 Hz]` derived from combined direct transmission + diffracted mid/high energy),
  - `occlusion_factor: f32` (`0.0` clear .. `1.0` heavily occluded, ready for `Voice`),
  - `apparent_pos: Vec3` (blends real source position with portal center when direct path is blocked and diffraction dominates, so sound appears to come FROM the open doorway!),
  - `effective_distance: f32`.
- `RoomAcoustics`:
  - Computed by tracing `reverb_rays` from listener through `AcousticScene`:
  - `enclosure: f32` (`0.0` open sky/field .. `1.0` fully enclosed room),
  - `mean_free_path_m: f32`,
  - `rt60_s: f32` (Sabine/Eyring-inspired decay time estimate from mean free path & average hit absorption, clamped `0.15..3.5 s`),
  - `early_reflections: f32` (`0.0..1.0`),
  - `reverb_send_scale: f32`,
  - `outdoor_exposure: f32` (`1.0 - enclosure`, directly drives smooth outdoor rain/wind/thunder muffling when stepping indoors!).
- `AcousticSolver`:
  - `evaluate_source(&self, scene: &dyn AcousticGeometry, listener: Vec3, source: Vec3, source_radius: f32) -> DirectPropagation`
  - `evaluate_listener_room(&self, scene: &dyn AcousticGeometry, listener: Vec3) -> RoomAcoustics`
  - Exponential temporal smoothing helper (`SmoothedAcousticState`) so walking across a doorway threshold or swinging a door never causes clicks or abrupt jumps!

### 2.3 Live `AudioEngine` / `mixer::Core` / `Voice` / `Reverb` Integration (`src/acoustics.rs` + existing files)
- Keep EVERY existing public method & signature on `AudioEngine`, `Mixer`, `SoundBank`, `Voice`, `Reverb`, and `Spatial` **100% backwards-compatible** (zero breaking changes to `/data/kestrel-range` or existing tests!).
- Add clean additive APIs:
  - `Voice` / `mixer::Core`: support explicit per-voice low-pass cutoff override (or richer `occlusion` + `apparent_pos` / `reverb_send` command) + dynamic `SetReverbRoom { decay_s, damping, wet_scale }` command on the lock-free ring so `reverb.rs` smoothly adapts RT60 & damping between open field, timber cottage, and stone hall!
  - `AudioEngine::set_voice_propagation(handle, &DirectPropagation)` and `AudioEngine::set_room_acoustics(&RoomAcoustics)` + high-level `AcousticMixerBridge` helper that updates tracked voices & room acoustics against an `AcousticScene` in `< 0.3 ms` per frame!

---

## 3. Acceptance Criteria

- **A1 (Unit & Integration Tests — `tests/acoustics_tests.rs`):**
  1. `material_transmission_stone_muffles_highs_far_more_than_wood_or_glass`: verifies high-band transmission & `lowpass_hz` ordering (`Air > Glass > Timber > Brick > Stone`) and clear line-of-sight gives `visibility == 1.0`, `lowpass_hz >= 18000.0`.
  2. `volumetric_occlusion_transitions_smoothly_across_corner`: sweeps source across a stone wall edge in 20 steps; verifies strictly smooth monotonic transition (no single-step jump `> 0.35`, smooth partial occlusion near edge).
  3. `portal_diffraction_bends_sound_through_open_door_and_responds_to_door_angle`: source outside room, listener inside; with door closed (`openness = 0.0`), heavily occluded (`combined_gain < 0.25`, `lowpass_hz < 1800 Hz`); with door open (`openness = 1.0`), diffraction boosts energy significantly (`> +6 dB` over closed), raises `lowpass_hz`, and pulls `apparent_pos` toward the doorway!
  4. `room_acoustics_distinguishes_open_field_timber_cottage_and_stone_hall`: verifies `open_field` (`enclosure < 0.15`, `outdoor_exposure > 0.85`), `timber_cottage` (`enclosure > 0.70`, short warm `rt60_s` ~ `0.35..0.9 s`), and `stone_hall` (`enclosure > 0.85`, longer `rt60_s > timber_cottage.rt60_s * 1.4`).
  5. `offline_mixer_renders_audible_muffling_and_reverb_shift_without_clicks`: drives `mixer::Core` offline (48 kHz stereo) through a 3-second walk from outdoor storm into a cottage; verifies spectral centroid drops measurably indoors (`centroid_indoor < centroid_outdoor * 0.65`), zero NaN/Inf, peak sample `< 1.0`, zero click discontinuities.
  6. `performance_budget_32_sources_plus_room_probe`: evaluates 32 spatial sources + 1 listener room probe in a 60-box multi-room village scene in **`< 0.5 ms` per frame** in `--release`!
- **A2 (Verification Showcase & Visual/Audio Artifacts — `examples/acoustics_showcase.rs`):**
  Writes to `/data/nocturne-scratch/w6-6/`:
  1. `storm_walk_indoor.wav` (48 kHz stereo, 6.0 s): synthetic storm rain + distant thunder + courtyard bell as listener walks from outdoor plaza → through open doorway → inside cottage → door closes behind them (audibly smooth muffling, doorway panning shift, warm indoor reverb!).
  2. `acoustic_field_map.png` (`1280×800`): crisp high-resolution 2D acoustic propagation heatmap & ray diagram of the multi-room cottage + courtyard showing: (a) walls & open/closed doorway portal, (b) sound pressure / dB + low-pass frequency heatmap radiating from an outdoor source, clearly curving around the open doorway while shadowed behind stone walls, (c) virtual diffraction rays & listener walk path!
  3. `spectrogram_walkthrough.png` (`1280×720`): clean time-vs-frequency spectrogram + RMS/centroid/outdoor-exposure curve plots of `storm_walk_indoor.wav`, visually proving high-frequency roll-off when stepping indoors and closing the door!
- **A3 (Hygiene & Gates):**
  - `nice -n 10 cargo test --release -p nocturne_audio` — ALL existing + new tests pass, **0 warnings**, **0 `unsafe`**.
  - `nice -n 10 cargo check --release --manifest-path /data/kestrel-range/Cargo.toml` passes with zero edits to Kestrel.
  - `nice -n 10 python3 -I tools/check_docs.py` and `nice -n 10 python3 -I tools/check_arch.py` exit `0`.
