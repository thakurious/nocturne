//! One-line `nocturne_physics` integration: spawn fractured shards as live convex-hull bodies.

use crate::shard::FractureResult;
use glam::Vec3;
use nocturne_core::{rng::Rng, SurfaceKind, Transform};
use nocturne_physics::{BodyDesc, BodyHandle, HullHandle, PhysicsWorld, Shape};

/// Directional + radial shatter impulse applied to spawned shards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactImpulse {
    /// World-space impact / crater point that radial impulses push away from.
    pub world_point: Vec3,
    /// Primary impact direction (normalized internally).
    pub direction: Vec3,
    /// Characteristic shard speed scale in m/s; impulses are scaled by shard mass.
    pub strength: f32,
    /// Outward radial fraction relative to `strength` (0 = purely directional).
    pub radial_spread: f32,
}

impl ImpactImpulse {
    pub fn new(world_point: Vec3, direction: Vec3, strength: f32, radial_spread: f32) -> Self {
        Self { world_point, direction, strength, radial_spread }
    }
}

/// Handle pair for one spawned shard, ready for rendering or gameplay bookkeeping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnedShard {
    pub body: BodyHandle,
    pub hull: HullHandle,
    pub shard_index: usize,
    pub mass: f32,
}

fn finite_or_zero(v: Vec3) -> Vec3 {
    if v.is_finite() { v } else { Vec3::ZERO }
}

fn safe_normalize(v: Vec3, fallback: Vec3) -> Vec3 {
    if v.is_finite() && v.length_squared() > 1e-10 {
        v.normalize()
    } else {
        fallback
    }
}

fn seed_hash(index: usize, centroid: Vec3) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for v in [centroid.x, centroid.y, centroid.z] {
        h ^= v.to_bits() as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Spawn every shard in `result` as a dynamic `Shape::ConvexHull` rigid body.
///
/// Each body starts at `parent_transform.transform_point(shard.local_centroid)` with the parent's
/// orientation and inherited velocity, then receives deterministic radial/directional blast and
/// spin impulses when `impact` is `Some`. Degenerate hulls are skipped without panicking.
#[allow(clippy::too_many_arguments)]
pub fn spawn_fracture_shards(
    world: &mut PhysicsWorld,
    result: &FractureResult,
    parent_transform: Transform,
    parent_linvel: Vec3,
    parent_angvel: Vec3,
    impact: Option<ImpactImpulse>,
    surface: SurfaceKind,
    density: f32,
    user_base: u64,
) -> Vec<SpawnedShard> {
    let parent_pos = finite_or_zero(parent_transform.pos);
    let parent_rot = if parent_transform.rot.is_finite() && parent_transform.rot.length_squared() > 1e-6 {
        parent_transform.rot.normalize()
    } else {
        glam::Quat::IDENTITY
    };
    let parent_linvel = finite_or_zero(parent_linvel);
    let parent_angvel = finite_or_zero(parent_angvel);
    let density = if density.is_finite() && density > 0.0 { density } else { 1000.0 };

    let impact = impact.and_then(|imp| {
        let strength = if imp.strength.is_finite() { imp.strength.max(0.0) } else { 0.0 };
        if strength <= 0.0 {
            return None;
        }
        Some(ImpactImpulse {
            world_point: finite_or_zero(imp.world_point),
            direction: safe_normalize(imp.direction, Vec3::NEG_Z),
            strength,
            radial_spread: if imp.radial_spread.is_finite() { imp.radial_spread.clamp(0.0, 2.0) } else { 0.0 },
        })
    });

    let mut spawned = Vec::with_capacity(result.shards.len());
    for (index, shard) in result.shards.iter().enumerate() {
        if shard.hull_points.len() < 4 || !shard.local_centroid.is_finite() || !(shard.volume > 0.0) {
            continue;
        }
        let Some(hull) = world.add_convex_hull(&shard.hull_points) else {
            continue;
        };
        let local_pos = shard.local_centroid;
        let world_pos = parent_pos + parent_rot * (local_pos * parent_transform.scale);
        if !world_pos.is_finite() {
            continue;
        }
        let body_mass = if (shard.volume * density).is_finite() && shard.volume * density > 1e-4 {
            shard.volume * density
        } else if shard.mass.is_finite() && shard.mass > 1e-4 {
            shard.mass
        } else {
            1e-4
        };

        let offset = world_pos - parent_pos;
        let inherited_vel = parent_linvel + parent_angvel.cross(offset);
        let mut desc = BodyDesc::new(Shape::ConvexHull(hull), world_pos).with_surface(surface);
        desc.rot = parent_rot;
        desc.linvel = finite_or_zero(inherited_vel);
        desc.angvel = Vec3::ZERO;
        desc.density = density;
        desc.mass = Some(body_mass);
        desc.linear_damping = 0.06;
        desc.angular_damping = 0.22;
        desc.ccd = true;
        desc.can_sleep = true;
        desc.user = user_base.wrapping_add(index as u64);
        let body = world.add_body(desc);

        if let Some(imp) = impact {
            let mut rng = Rng::new(seed_hash(index, shard.local_centroid));
            let jitter = rng.range(0.82, 1.18);
            let spin_scale = rng.range(0.45, 1.15);
            let spin_dir = rng.unit_sphere();

            let to_shard = world_pos - imp.world_point;
            let dist = to_shard.length();
            let radial_dir = safe_normalize(to_shard, safe_normalize(world_pos - parent_pos, imp.direction));
            let falloff = 1.0 / (1.0 + 0.35 * dist);
            let mut delta = imp.direction * imp.strength;
            if imp.radial_spread > 0.0 {
                delta += radial_dir * (imp.strength * imp.radial_spread * 0.85);
            }
            delta.y += imp.strength * 0.16;
            let impulse = delta * (falloff * jitter) * body_mass;
            if impulse.is_finite() && impulse.length_squared() > 0.0 {
                world.apply_impulse(body, impulse, None);
            }
            let spin = spin_dir * (imp.strength * 0.9 * spin_scale);
            if spin.is_finite() {
                if let Some(b) = world.body_mut(body) {
                    b.angvel += spin;
                }
            }
        }

        spawned.push(SpawnedShard { body, hull, shard_index: index, mass: body_mass });
    }
    spawned
}
