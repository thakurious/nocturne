//! Fly camera now lives in the reusable `nocturne_gameplay` crate (`nocturne_gameplay::freecam`); Kestrel re-exports
//! it so `crate::freecam::{FreeCam, FlyInput}` call sites stay unchanged.

pub use nocturne_gameplay::freecam::*;
