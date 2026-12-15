# kestrel_content

Kestrel Range game content built on top of `nocturne_procgen`: the level site plan and `generate_level`,
the 31 Kestrel procedural PBR material recipes, and the themed mesh kit (architecture, site furniture,
equipment, nature, toybox props, machines and weapons). The engine crate `nocturne_procgen` stays
game-agnostic; everything Kestrel-specific lives here.

## Modules

- `src/level/mod.rs`: `generate_level`; submodules `builder` (`Builder`, `PieceSet`, `PartLibrary` builders), `check` (collider/level checks and `level_hash`), `world` (site plan), `nature` (scatter population), `reservoir` (water basin).
- `src/kit/mod.rs`: Kestrel mesh kit (`Piece`/`Assembly` aliases over `nocturne_procgen::meshkit` with `MaterialKind`); submodules `arch`, `site`, `equip`, `nature`, `toybox`, `machines`, `weapons`, `greeble`.
- `src/materials/mod.rs`: `MaterialKind` (31 looks), `generate`, `material_def`, `material_defs`; submodule `recipes` (one recipe per material, built on `nocturne_procgen::texgen::kit`).
- `src/lib.rs`: re-exports `generate_level` and all items/modules of `nocturne_procgen::types` (`LevelGenParams`, `LevelGenParams::fast`, `LevelDesc`, `MaterialDef`, `PartLibrary`, etc.).
- `examples/level_preview.rs`: software-rendered kit turntables and level views (built-in PNG writer, no extra crates).

## Public types and functions

| Name | Signature | When to use |
|---|---|---|
| `generate_level` | `pub fn generate_level(p: &LevelGenParams) -> LevelDesc` | Build the full Kestrel Range `LevelDesc` from a seed. |
| `MaterialKind` | `pub enum MaterialKind` | Names the 31 Kestrel PBR surface looks (`MaterialKind::all()`). |
| `MaterialKind::name` | `pub fn name(self) -> &'static str` | Stable snake_case material name used to match `MaterialDef::name`. |
| `generate` | `pub fn generate(kind: MaterialKind, size: u32, seed: u64) -> TextureSet` | Generate one tileable albedo/normal/ORM texture set. |
| `material_def` | `pub fn material_def(kind: MaterialKind, size: u32, seed: u64) -> MaterialDef` | Texture set plus scalar material parameters for the renderer. |
| `material_defs` | `pub fn material_defs(kinds: &[MaterialKind], size: u32, seed: u64) -> Vec<MaterialDef>` | Generate many materials in parallel with deterministic order. |
| `level_hash` | `pub fn level_hash(l: &LevelDesc) -> u64` | Deterministic content hash of meshes, statics, dynamics, scatter, terrain and water. |
| `Builder` | `pub struct Builder` | Mesh/material registry and piece placement used by the level layout. |
| `build_parts` | `pub fn build_parts(b: &mut Builder) -> PartLibrary` | Register the enemy, weapon and projectile assemblies into a `PartLibrary`. |
| `Piece` | `pub type Piece = ProcPiece<MaterialKind>` | Static Kestrel kit piece with `MaterialKind` material keys. |
| `Assembly` | `pub type Assembly = ProcAssembly<MaterialKind>` | Multi-part Kestrel assembly with `MaterialKind` material keys. |

## Tests

- `nice -n 10 cargo test --release -p kestrel_content` — moved level + kit tests and material recipe tests.
- `nice -n 10 cargo run --release -p kestrel -- --headless-sim --ticks 3600 --bot` — proves the level layout and
  deterministic `level_hash` stay identical for the playable game.

## Feature limits

- `generate_level` builds one specific map layout (the Kestrel Range proving ground); a different game uses
  `nocturne_procgen` tools directly or writes its own level builder.
- The material recipes are Kestrel-specific looks; another game defines its own `MaterialKind` and recipes on
  `nocturne_procgen::texgen::kit`.
- Mesh kit pieces are themed for Kestrel Range; generic primitives and `Part`/`Piece`/`Assembly` live in
  `nocturne_procgen::meshkit`.
