//! The Kestrel Range site plan and `generate_level`.
//!
//! Guides consulted (see docs/guide-notes/procgen-meshkit-level.md): ProceduralToolkit (modular footprint facades,
//! used only for the wall-with-openings layout idea), Leonida (lot filling + landmark exclusion buffers + container
//! pitch, reused for the container yard and keep-out zones), BrogueCE (chokepoint thinking for lane layout),
//! scatter + tree-growth guides (Poisson placement, branching recipe).
//!
//! SITE PLAN (metres, -Z = north, origin = centre, floor level `base` = terrain::FLOOR_HEIGHT):
//!   yard apron (4,12) 56x44 .. spawn (6,31.5) facing north .. toybox (6,16)
//!   north: command bunker (0,-50) 12x8, bunkers (-24,-46) and (25,-47) 8x6, low walls + jersey line;
//!          radar hill (-38,-88) raised ~7 m; antenna tower (45,-85)
//!   east:  container yard (48..92, -26..0), 14 containers, 2 stacked, 1 open tunnel
//!   west:  firing range, 3 lanes x=-66,-61,-56 from firing line z=29 north to the bullet trap (z=-84), targets at 25/50/100 m
//!   south: hangar (-16,66) facing north, tank farm (22,60..69), generators, pipe runs, trailer
//!   ring road r=100 (6 m wide) with 25 light pylons, 4 spurs, perimeter fence r=114 with the gate at (0,114),
//!   watchtowers NE/NW/SW at r=108, landing pad (-42,8).

pub mod builder;
pub mod check;
mod nature;
mod reservoir; // W4-W11
mod world;

pub use world::generate_level;
