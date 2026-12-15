# W3: the rifle. Newer model, moving parts, reload

Read `docs/WAVE4.md` first. `R` = `/home/saurabh/.t3/scratch/2026-12-14-in-data-blueprint-we-have-a3c4e03d`.

## Goal

The first-person rifle in the game `kestrel` currently uses an older model that is one fused mesh
(`assets/weapons/vx9/vx9.glb`), so nothing on it can move. Replace it with the newer model, which has 32 separate
named parts, and make the parts move: the bolt cycles on every shot, and a reload shows the magazine leaving, a
new one going in, and the bolt going forward.

## The newer model (already in the workspace; use only these files)

`R/assets/weapons/vx9_next/`:

| File | Content |
|---|---|
| `vx9_low.glb` | the rifle, 32 named parts, about 31,800 triangles |
| `tex/vx9_albedo.png`, `tex/vx9_normal.png`, `tex/vx9_orm.png` | one 4096 x 4096 texture set for the whole rifle. ORM = red occlusion, green roughness, blue metallic. Normal map is tangent space, +Y up |
| `vx9_parts.json` | for each part: `parent`, `pivot_gun_local_m`, `motion` (slide / hinge / rotate / none), `axis`, `travel`, and `extreme_pose_gun_local` (`translate_m`, `rotate_deg_xyz`) = the part's pose at full travel, measured from the rest pose. Also `sockets` (`Muzzle`, `Ejection`, `MagWell`, `OpticMount`, `HandR`, `HandL`) and `ejection_direction_gun_local` |
| `events.json` | for each animation clip (`fire`, `fire_last`, `dry_fire`, `reload_empty`, `reload_tactical`, `draw`, `holster`, ...), the named moments in seconds from the clip's start |

Frame of the model ("gun-local"): +X right, +Y up, -Z toward the muzzle, metres. Rest pose: stock extended, bolt
forward, dust cover closed, magazine seated.

`R/assets/weapons/vx9_attachments/` (optics, suppressor, light, laser, foregrip) is NOT part of this task.
Do not delete or change `R/assets/weapons/vx9/`.

## Read before writing code

1. `crates/kestrel/src/assets.rs` (how the rifle is loaded and split into meshes today: `load_vx9`,
   `build_imported_rifle`, `VmAsset`), `crates/kestrel/src/viewmodel.rs` (all of it), and
   `crates/kestrel/src/modes/mod.rs` around the call to `assets::load_vx9`.
2. `crates/kestrel_proto/src/lib.rs`: `WeaponView`, `WeaponPhase`, `GameEvent`. This contract is frozen: do not edit it.
3. `crates/kestrel_sim/src/weapons.rs`: how a reload is timed (`Phase::Reloading { t, dur, .. }`).
4. `crates/kiln_asset/src/` : `load_glb_file`, `attach_texture_set`, `ops::parse_parts_json`, and
   `crates/kiln_asset/tests/weapons.rs` (test `vx9_low_named_parts` already loads this model).
5. `crates/kestrel/examples/inspect_glb.rs`: prints a model's parts. Run it on the new file first.
6. Guides (read-only): `/data/blueprintbin/library/guides/animate-characters/secondary-motion-springs/README.md`,
   `/data/blueprintbin/library/guides/controls-feel/game-feel/README.md`.

## Shared files you may add lines to

- `crates/kestrel/src/main.rs` or `crates/kestrel/src/lib.rs`: one `mod vx9_anim;` line.
- `crates/kestrel/src/modes/mod.rs` and `crates/kestrel/src/game.rs`: only the lines that load the rifle asset or
  call the viewmodel. Here, and only here, you may also CHANGE an existing line if the call's arguments changed;
  mark each changed line `// W4-W3`.
- `crates/kestrel/src/script.rs`: new script entries only.
- `crates/kestrel_sim/src/weapons.rs`: you may change ONE number, the pulse rifle's reload duration, to 2.40
  seconds, and nothing else. Run `nice -n 10 cargo test --release -p kestrel_sim` afterwards; if a test depended
  on the old value, update only that expected value and say so in your report.
- `crates/kiln_asset/src/**`: new functions only, if a loader helper is missing.

## What to build

### 1. Loading

- Load `vx9_next/vx9_low.glb`, attach the texture set, parse `vx9_parts.json` and `events.json`. Keep every named
  part as its own mesh with its own pivot, so each can be drawn with its own transform.
- The renderer stores hero textures at a limited size. Find that limit in the existing code path for the old
  2048 px rifle textures. If it is below 4096, downsample the new textures once at load (2x2 box filter; for the
  normal map, average then renormalise). Report the texture memory line printed at startup
  (`material textures: ... VRAM ...`) before and after your change. It must not grow by more than 24 MB.
- If the new files are missing or fail to load, fall back to the old model exactly as today, with one log line.
- Parts that would be invisible or wrong in first person (a sling hanging in the air, the spare magazine) are
  hidden by name in one clearly named list. The old code hides the sling by cutting the mesh: with separate
  parts that is no longer needed.

### 2. Part animation (`crates/kestrel/src/vx9_anim.rs`)

A pure function, no state, no randomness:

```rust
/// Pose of every moving part at one moment. `PartPose` is a translation and a rotation relative to the part's rest
/// pose, applied about the part's pivot, in gun-local space.
pub fn rifle_part_poses(input: &RifleAnimInput) -> RifleAnimPose;
pub struct RifleAnimInput {
    pub reload: Option<(ReloadKind, f32)>, // which reload and seconds since it started
    pub since_shot: f32,                   // seconds since the last shot (large if none)
    pub ammo_in_mag: u32,
    pub trigger_held: bool,
}
pub enum ReloadKind { Empty, Tactical }    // Empty: the magazine ran dry, the bolt is locked back
```

Movements, all limited to each part's `extreme_pose_gun_local` (a part never exceeds its travel):

- **Fire cycle** (`events.json` clip `fire`): bolt carrier group, bolt and charging handle stay as one unit except
  that the charging handle does NOT move when firing; the carrier slides fully back and returns within 0.066 s
  (`round_chambered`). The ejection port cover swings open on the first shot and stays open. The trigger rotates
  while held. The hammer follows the carrier. After the last round (`fire_last`) the carrier stays locked back.
- **Reload, empty** (`reload_empty`; moments in seconds: `mag_release` 0.27, `mag_out` 0.42, `mag_from_pouch` 0.60,
  `mag_insert` 1.40, `mag_seat` 1.60, `bolt_release` 2.13, `bolt_forward` 2.25): the magazine catch button presses
  at `mag_release`; the magazine slides out along the magwell axis between `mag_release` and `mag_out`, then falls
  away and is hidden; from `mag_insert` a full magazine travels up the magwell axis and is seated at `mag_seat`
  with a small overshoot and settle; the bolt catch moves at `bolt_release` and the carrier snaps forward by
  `bolt_forward`.
- **Reload, tactical** (`reload_tactical`; `mag_release` 0.27, `mag_out` 0.50, `mag_insert` 1.48, `mag_seat` 1.76):
  the same magazine moves, the bolt stays forward.
- The simulation reports reload progress as a fraction `p` from 0 to 1 over its own duration. Convert with
  `seconds = p * duration`; choose `ReloadKind::Empty` when the magazine held 0 rounds when the reload started.
- Motion curves: parts driven by springs or the hand ease in and out (smoothstep or a critically damped spring
  evaluated in closed form); parts driven by a spring release (bolt forward, magazine catch) accelerate and stop
  hard. No linear constant-speed moves.

### 3. Viewmodel

- `Viewmodel` in `viewmodel.rs` draws one instance per visible part, each with
  `root * part_rest_transform * pose_about_pivot`. Previous-frame transforms must be supplied per part the same
  way the existing code does for the whole gun, so motion blur and anti-aliasing stay correct.
- The existing whole-gun motion for reload (`reload_key`: the gun dips and tilts) stays, re-timed so the gun is
  tilted while the magazine is changed and level again by `bolt_forward`.
- Muzzle flash and tracer origin use the `Muzzle` socket; shell ejection uses `Ejection` and
  `ejection_direction_gun_local`.
- Everything about the other four weapons is unchanged.

## Acceptance criteria

Tests (`nice -n 10 cargo test --release -p kestrel`; pure functions, no GPU):

1. At rest (`reload: None`, `since_shot` large, `ammo_in_mag` > 0) every part pose is the identity.
2. For both reload kinds, sampling the clip every 1/240 s: no part moves more than its travel; every part's
   translation changes by less than 12 mm and rotation by less than 8 degrees between consecutive samples,
   except at the single moment a hidden magazine is swapped; at the end every part is back at rest (identity
   within 0.1 mm and 0.1 degree) and the magazine is visible.
3. Magazine: fully seated before `mag_release`, at full travel or hidden between `mag_out` and `mag_insert`,
   seated again from `mag_seat` (within 0.5 mm).
4. Empty reload: the carrier is at full rear travel from the start until `bolt_release` and within 0.5 mm of
   forward at `bolt_forward` + 0.02 s. Tactical reload: the carrier never moves.
5. Fire cycle: the carrier reaches at least 90 percent of its travel at some time in (0, 0.066 s) and is forward
   (within 0.5 mm) by 0.075 s; the charging handle pose is the identity throughout.
6. The loader finds all 32 named parts, every pivot is inside that part's bounding box grown by 20 mm, and every
   part named in the animation exists in the model.
7. Total triangles drawn for the rifle in first person are below 34,000.
8. Fallback: pointing the loader at a directory without the new files loads the old rifle and returns `Ok`.
9. Existing tests of `kestrel` (58) and `kestrel_sim` (63) still pass.

Checks that need the GPU (under the GPU lock):

10. `flock R/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --selftest` exits 0.
11. Bench: `flock R/target/gpu.lock nice -n 10 cargo run --release -p kestrel -- --bench --seconds 4`: report
    the average frame time before and after your change (run "before" first, before you edit anything). It must
    not get worse by more than 0.3 ms.

Pictures for the orchestrator's review, in `R/captures/w4-W3/`, size 1600x1000:

- `--capture --script reload:` at 10 moments spread over the reload: one set for an empty reload, one for a
  tactical reload (add scripts `reload_empty` and `reload_tactical` if the existing `reload` script cannot select
  the kind).
- `--script fire_rifle` at 3 moments within 0.08 s of a shot, and `--script ads`, and `--script idle`.
- Run `--list-scripts` to see how the existing scripts and their capture times work.

## Out of scope

Hands and arms, attachments, sounds for the reload moments, the other four weapons, a third-person view of the
rifle, changing `kestrel_proto`. Do not start them.
