//! nocturne_ai: the AI toolkit for Kestrel Range (navigation, perception, behaviour trees, steering).
//!
//! Pure CPU, deterministic, engine-agnostic: world queries (line of sight, probes) come in as closures.
//! See docs/ARCHITECTURE.md section 5.4 and docs/guide-notes/ai.md for which guides informed what.

pub mod nav;
pub mod perception;
pub mod bt;
pub mod steering;
pub mod traffic;
pub mod utility;

pub use glam::{Vec2, Vec3};
pub use traffic::{
    IntersectionSignalState, SignalColor, SignalPhase, TrafficAgent, TrafficConfig, TrafficLane,
    TrafficNetwork, TrafficNode, TrafficObstacle, TrafficSim, TrafficVehicleSpec,
    STOP_LINE_BACKOFF_M,
};
