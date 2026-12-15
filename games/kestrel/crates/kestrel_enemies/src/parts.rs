//! Lookup tables over `nocturne_procgen::types::PartLibrary`: resolves the real part/socket/scalar names
//! baked by `nocturne_procgen::meshkit::kit::machines` ("drone", "walker", "turret") once at construction so
//! the rest of the crate can refer to parts by name without rescanning a `HashMap` every tick
//! (determinism note: this table is built once from data, never iterated in `HashMap` order at runtime).

use kestrel_proto::Model;
use nocturne_core::{Transform, Vec3};
use nocturne_procgen::types::PartLibrary;

#[derive(Clone, Debug, Default)]
pub struct Assembly {
    pub name: &'static str,
    /// `(part name, index into PartLibrary::assemblies[name])`, in the order they were authored.
    pub parts: Vec<(&'static str, u16)>,
    pub sockets: Vec<(&'static str, Transform)>,
}

impl Assembly {
    pub fn part_index(&self, name: &str) -> Option<u16> {
        self.parts.iter().find(|(n, _)| *n == name).map(|(_, i)| *i)
    }
    pub fn model(&self, name: &str) -> Model {
        Model::Part { assembly: self.name, part: self.part_index(name).unwrap_or(0) }
    }
    pub fn socket(&self, name: &str) -> Transform {
        self.sockets.iter().find(|(n, _)| *n == name).map(|(_, t)| *t).unwrap_or(Transform::IDENTITY)
    }
    /// Half-extents of a plausible debris box for this part, by name (approximate; used only for
    /// `spawn_debris`'s `half_extents`/`mass`, never for gameplay collision).
    pub fn debris_size(&self, name: &str) -> (Vec3, f32) {
        debris_heuristic(name)
    }
}

fn names_for<const N: usize>(known: [&'static str; N]) -> [&'static str; N] {
    known
}

fn build_assembly(lib: &PartLibrary, name: &'static str, part_names: &[&'static str], socket_names: &[&'static str]) -> Assembly {
    let defs = lib.assemblies.get(name);
    let mut parts = Vec::new();
    for &pn in part_names {
        if let Some(v) = defs {
            if let Some(i) = v.iter().position(|p| p.name == pn) {
                parts.push((pn, i as u16));
            }
        }
    }
    let mut sockets = Vec::new();
    if let Some(list) = lib.sockets.get(name) {
        for &sn in socket_names {
            if let Some((_, t)) = list.iter().find(|(n, _)| n == sn) {
                sockets.push((sn, *t));
            }
        }
    }
    Assembly { name, parts, sockets }
}

/// All resolved per-assembly tables plus the handful of scalars each machine's animation needs, with
/// sane fallbacks (matching `nocturne_procgen::meshkit::kit::machines`'s doc comments) if a scalar is ever
/// missing from the supplied `PartLibrary` (e.g. a mock in tests).
pub struct PartTables {
    pub drone: Assembly,
    pub walker: Assembly,
    pub turret: Assembly,
    // drone: span/rotor_radius are carried through for completeness (e.g. a future precise rotor-tip
    // speed or silhouette-based LOD) but no current animation needs them beyond `hover_height`.
    #[allow(dead_code)]
    pub drone_rotor_radius: f32,
    #[allow(dead_code)]
    pub drone_span: f32,
    pub drone_hover_height: f32,
    // walker
    pub leg_upper_len: f32,
    pub leg_lower_len: f32,
    pub foot_len: f32,
    pub rest_stance_radius: f32,
    pub body_height: f32,
    #[allow(dead_code)]
    pub body_length: f32,
    // turret
    pub pitch_min: f32,
    pub pitch_max: f32,
}

fn scalar(lib: &PartLibrary, key: &str, default: f32) -> f32 {
    lib.scalar(key).unwrap_or(default)
}

impl PartTables {
    pub fn build(lib: &PartLibrary) -> Self {
        let drone = build_assembly(
            lib,
            "drone",
            &names_for(["pod", "frame", "eye_gimbal", "eye", "gun", "rotor0", "rotor1", "rotor2", "rotor3"]),
            &names_for(["muzzle", "eye", "rotor0", "rotor1", "rotor2", "rotor3"]),
        );
        let walker = build_assembly(
            lib,
            "walker",
            &names_for(["body", "frame", "abdomen", "core", "head", "eye", "mandible_l", "mandible_r", "leg_upper", "leg_lower", "foot"]),
            &names_for(["hip0", "hip1", "hip2", "hip3", "hip4", "hip5", "muzzle"]),
        );
        let turret = build_assembly(
            lib,
            "turret",
            &names_for(["base", "yaw", "pitch", "sensor_body", "sensor"]),
            &names_for(["yaw_pivot", "pitch_pivot", "muzzle", "muzzle_l", "muzzle_r"]),
        );
        Self {
            drone,
            walker,
            turret,
            drone_rotor_radius: scalar(lib, "drone.rotor_radius", 0.19),
            drone_span: scalar(lib, "drone.span", 1.16),
            drone_hover_height: scalar(lib, "drone.hover_height", 1.4),
            leg_upper_len: scalar(lib, "walker.leg_upper_len", 0.55),
            leg_lower_len: scalar(lib, "walker.leg_lower_len", 0.78),
            foot_len: scalar(lib, "walker.foot_len", 0.1),
            rest_stance_radius: scalar(lib, "walker.rest_stance_radius", 0.98),
            body_height: scalar(lib, "walker.body_height", 0.86),
            body_length: scalar(lib, "walker.body_length", 1.2),
            pitch_min: scalar(lib, "turret.pitch_min", -0.5),
            pitch_max: scalar(lib, "turret.pitch_max", 1.1),
        }
    }
}

/// Rough box half-extents (m) and mass (kg) for a named part's debris body. Hand-tuned from the
/// geometry authored in `nocturne_procgen::meshkit::kit::machines` (no collider data ships with the mesh, so
/// this is our own estimate); listed in the final report for S1 (sim) to adjust if real numbers differ.
fn debris_heuristic(name: &str) -> (Vec3, f32) {
    match name {
        "pod" => (Vec3::new(0.22, 0.18, 0.26), 3.5),
        "frame" => (Vec3::new(0.18, 0.14, 0.2), 2.0),
        "eye_gimbal" | "eye" => (Vec3::new(0.07, 0.07, 0.07), 0.4),
        "gun" => (Vec3::new(0.05, 0.05, 0.22), 1.2),
        "rotor0" | "rotor1" | "rotor2" | "rotor3" => (Vec3::new(0.19, 0.02, 0.19), 0.6),
        "body" => (Vec3::new(0.3, 0.1, 0.5), 9.0),
        "abdomen" => (Vec3::new(0.22, 0.18, 0.26), 3.0),
        "core" => (Vec3::new(0.08, 0.08, 0.08), 0.5),
        "head" => (Vec3::new(0.1, 0.07, 0.12), 1.3),
        "mandible_l" | "mandible_r" => (Vec3::new(0.02, 0.1, 0.03), 0.3),
        "leg_upper" => (Vec3::new(0.05, 0.3, 0.05), 1.6),
        "leg_lower" => (Vec3::new(0.04, 0.4, 0.04), 1.1),
        "foot" => (Vec3::new(0.04, 0.045, 0.04), 0.3),
        "base" => (Vec3::new(0.3, 0.55, 0.3), 24.0),
        "yaw" => (Vec3::new(0.3, 0.2, 0.3), 9.0),
        "pitch" => (Vec3::new(0.2, 0.1, 0.5), 6.0),
        "sensor_body" | "sensor" => (Vec3::new(0.05, 0.03, 0.05), 0.4),
        _ => (Vec3::splat(0.1), 1.0),
    }
}
