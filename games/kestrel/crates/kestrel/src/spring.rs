//! Closed-form damped springs now live in the reusable `nocturne_gameplay` crate; Kestrel re-exports them so existing
//! `crate::spring::*` call sites stay unchanged.

pub use nocturne_gameplay::spring::*;
