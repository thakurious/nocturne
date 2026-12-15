//! nocturne_trace: CPU ray tracing against triangle meshes.
//!
//! Used for work that needs exact visibility but not every frame: tracing what light probes see (bounce light),
//! the reference path tracer that checks the real-time lighting, and later sound occlusion.
//!
//! Two levels, the usual arrangement:
//!   * [`MeshBvh`]: a bounding-volume hierarchy over one mesh's triangles, in the mesh's own space. Built once per mesh.
//!   * [`Scene`]: a hierarchy over instances (a mesh + a transform + a caller-defined `tag`). Rays are transformed into
//!     each candidate instance's space, so thousands of instances of one mesh share one `MeshBvh`.
//!
//! Rays are `origin + t * dir`. `dir` does not have to be unit length; `t` is in units of `dir`'s length and is the
//! same number in world and mesh space. Triangles are double-sided.

mod bvh;
pub mod probes;
mod scene;

pub use bvh::{MeshBvh, MeshHit};
pub use scene::{Hit, Instance, Scene};
