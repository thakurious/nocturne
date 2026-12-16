//! nocturne_platform: reusable window/surface setup, rebindable action input and asset path helpers.
//!
//! The crate is deliberately game-agnostic and depends only on engine crates (`nocturne_core`, `glam`, `wgpu`,
//! `winit`), never on `kestrel*`. Games build their own action ids and bindings on top of these primitives.

pub mod input;
pub mod paths;
pub mod surface;
