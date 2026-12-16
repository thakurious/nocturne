//! Per-part compound hitboxes and ballistic/melee armor penetration.
//!
//! Generic and data-driven: a [`HitboxRig`] is a list of oriented [`HitZone`] shapes (box, sphere, capsule),
//! each carrying an ordered list of [`ArmorLayer`] materials from outermost to innermost. [`HitboxRig::resolve_impact`]
//! performs exact analytical ray intersection against every oriented shape, evaluates obliquity-scaled effective
//! thickness, deterministic glancing ricochet, multi-layer penetration with velocity/energy attenuation, armor
//! durability degradation, spalling and multi-zone pass-through, and returns a rich [`ImpactReport`].

use glam::{Quat, Vec3};
use std::cmp::Ordering;

fn finite_f32(x: f32, fallback: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        fallback
    }
}

fn finite_vec(v: Vec3) -> Vec3 {
    if v.is_finite() {
        v
    } else {
        Vec3::ZERO
    }
}

fn safe_normalize(v: Vec3, fallback: Vec3) -> Vec3 {
    if v.is_finite() && v.length_squared() > 1e-12 {
        v.normalize()
    } else {
        fallback
    }
}

fn safe_quat(q: Quat) -> Quat {
    if q.is_finite() && q.length_squared() > 1e-8 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn hash01(mut x: u64) -> f32 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^= x >> 33;
    ((x >> 40) as f32) / 16_777_216.0
}

// ---------------------------------------------------------------------------------------------------
// Materials

/// Surface material of one armor layer. Units: Brinell hardness (relative), kg/m^3, RHA equivalence,
/// angles in degrees, spall/brittleness in `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmorMaterial {
    pub name: &'static str,
    pub hardness_bh: f32,
    pub density_kg_m3: f32,
    pub rha_multiplier: f32,
    pub base_ricochet_deg: f32,
    pub full_ricochet_deg: f32,
    pub spall_factor: f32,
    pub brittleness: f32,
}

impl ArmorMaterial {
    pub const ROLLED_STEEL: Self = Self {
        name: "RolledSteel",
        hardness_bh: 145.0,
        density_kg_m3: 7850.0,
        rha_multiplier: 1.0,
        base_ricochet_deg: 62.0,
        full_ricochet_deg: 80.0,
        spall_factor: 0.35,
        brittleness: 0.18,
    };
    pub const HARDENED_PLATE: Self = Self {
        name: "HardenedPlate",
        hardness_bh: 520.0,
        density_kg_m3: 7900.0,
        rha_multiplier: 1.65,
        base_ricochet_deg: 64.0,
        full_ricochet_deg: 82.0,
        spall_factor: 0.28,
        brittleness: 0.26,
    };
    pub const CHAINMAIL: Self = Self {
        name: "Chainmail",
        hardness_bh: 190.0,
        density_kg_m3: 5200.0,
        rha_multiplier: 0.30,
        base_ricochet_deg: 72.0,
        full_ricochet_deg: 88.0,
        spall_factor: 0.12,
        brittleness: 0.10,
    };
    pub const CERAMIC_COMPOSITE: Self = Self {
        name: "CeramicComposite",
        hardness_bh: 1350.0,
        density_kg_m3: 3850.0,
        rha_multiplier: 2.20,
        base_ricochet_deg: 55.0,
        full_ricochet_deg: 74.0,
        spall_factor: 0.70,
        brittleness: 0.88,
    };
    pub const KEVLAR: Self = Self {
        name: "Kevlar",
        hardness_bh: 35.0,
        density_kg_m3: 1440.0,
        rha_multiplier: 0.22,
        base_ricochet_deg: 78.0,
        full_ricochet_deg: 92.0,
        spall_factor: 0.18,
        brittleness: 0.22,
    };
    pub const TIMBER: Self = Self {
        name: "Timber",
        hardness_bh: 22.0,
        density_kg_m3: 640.0,
        rha_multiplier: 0.09,
        base_ricochet_deg: 80.0,
        full_ricochet_deg: 93.0,
        spall_factor: 0.08,
        brittleness: 0.60,
    };
    pub const FLESH: Self = Self {
        name: "Flesh",
        hardness_bh: 4.0,
        density_kg_m3: 1060.0,
        rha_multiplier: 0.06,
        base_ricochet_deg: 88.0,
        full_ricochet_deg: 96.0,
        spall_factor: 0.05,
        brittleness: 0.12,
    };
    pub const CHITIN: Self = Self {
        name: "Chitin",
        hardness_bh: 110.0,
        density_kg_m3: 1250.0,
        rha_multiplier: 0.42,
        base_ricochet_deg: 66.0,
        full_ricochet_deg: 84.0,
        spall_factor: 0.38,
        brittleness: 0.48,
    };

    pub fn rolled_steel() -> Self {
        Self::ROLLED_STEEL
    }
    pub fn hardened_plate() -> Self {
        Self::HARDENED_PLATE
    }
    pub fn chainmail() -> Self {
        Self::CHAINMAIL
    }
    pub fn ceramic_composite() -> Self {
        Self::CERAMIC_COMPOSITE
    }
    pub fn kevlar() -> Self {
        Self::KEVLAR
    }
    pub fn timber() -> Self {
        Self::TIMBER
    }
    pub fn flesh() -> Self {
        Self::FLESH
    }
    pub fn chitin() -> Self {
        Self::CHITIN
    }

    // CamelCase aliases matching the names used in design documents.
    #[allow(non_upper_case_globals)]
    pub const RolledSteel: Self = Self::ROLLED_STEEL;
    #[allow(non_upper_case_globals)]
    pub const HardenedPlate: Self = Self::HARDENED_PLATE;
    #[allow(non_upper_case_globals)]
    pub const Chainmail: Self = Self::CHAINMAIL;
    #[allow(non_upper_case_globals)]
    pub const CeramicComposite: Self = Self::CERAMIC_COMPOSITE;
    #[allow(non_upper_case_globals)]
    pub const Kevlar: Self = Self::KEVLAR;
    #[allow(non_upper_case_globals)]
    pub const Timber: Self = Self::TIMBER;
    #[allow(non_upper_case_globals)]
    pub const Flesh: Self = Self::FLESH;
    #[allow(non_upper_case_globals)]
    pub const Chitin: Self = Self::CHITIN;
}

/// One physical layer of armor. `integrity` runs `1.0` pristine to `0.0` shattered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmorLayer {
    pub material: ArmorMaterial,
    pub thickness_mm: f32,
    pub integrity: f32,
}

impl ArmorLayer {
    pub fn new(material: ArmorMaterial, thickness_mm: f32) -> Self {
        Self { material, thickness_mm: finite_f32(thickness_mm, 0.0).max(0.0), integrity: 1.0 }
    }
}

// ---------------------------------------------------------------------------------------------------
// Hitbox shapes and zones

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HitZoneShape {
    Box { half_extents: Vec3 },
    Capsule { half_height: f32, radius: f32 },
    Sphere { radius: f32 },
}

#[derive(Clone, Debug)]
pub struct HitZone {
    pub id: u32,
    pub name: &'static str,
    /// Game-defined part tag (Head, Chest, Limb, Turret, Hull, ...).
    pub part_tag: u16,
    pub damage_multiplier: f32,
    pub local_pos: Vec3,
    pub local_rot: Quat,
    pub shape: HitZoneShape,
    /// Armor layers from outermost to innermost.
    pub layers: Vec<ArmorLayer>,
}

impl HitZone {
    pub fn total_thickness_mm(&self) -> f32 {
        self.layers.iter().map(|l| l.thickness_mm.max(0.0)).sum()
    }
}

// ---------------------------------------------------------------------------------------------------
// Projectiles and impact reports

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileSpec {
    pub name: &'static str,
    pub mass_grams: f32,
    pub caliber_mm: f32,
    pub velocity_mps: f32,
    /// Reference RHA penetration at 0 degrees normal incidence at muzzle velocity (mm).
    pub penetration_rha_mm: f32,
    pub damage: f32,
    pub damage_kind: DamageKind,
    /// 0..1: how strongly the projectile bites into armor instead of glancing (AP caps > FMJ > blades).
    pub ricochet_resistance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DamageKind {
    BallisticAp,
    BallisticFmj,
    BallisticHollowPoint,
    MeleeSlash,
    MeleeThrust,
    MeleeBlunt,
}

impl ProjectileSpec {
    pub fn ap_rifle() -> Self {
        Self {
            name: "AP Rifle",
            mass_grams: 9.6,
            caliber_mm: 7.62,
            velocity_mps: 880.0,
            penetration_rha_mm: 65.0,
            damage: 72.0,
            damage_kind: DamageKind::BallisticAp,
            ricochet_resistance: 0.82,
        }
    }
    pub fn fmj_rifle() -> Self {
        Self {
            name: "FMJ Rifle",
            mass_grams: 9.5,
            caliber_mm: 7.62,
            velocity_mps: 830.0,
            penetration_rha_mm: 42.0,
            damage: 65.0,
            damage_kind: DamageKind::BallisticFmj,
            ricochet_resistance: 0.45,
        }
    }
    pub fn hollow_point_rifle() -> Self {
        Self {
            name: "Hollow Point",
            mass_grams: 9.0,
            caliber_mm: 7.62,
            velocity_mps: 780.0,
            penetration_rha_mm: 22.0,
            damage: 82.0,
            damage_kind: DamageKind::BallisticHollowPoint,
            ricochet_resistance: 0.22,
        }
    }
    pub fn sword_slash() -> Self {
        Self {
            name: "Sword Slash",
            mass_grams: 1200.0,
            caliber_mm: 0.0,
            velocity_mps: 18.0,
            penetration_rha_mm: 14.0,
            damage: 55.0,
            damage_kind: DamageKind::MeleeSlash,
            ricochet_resistance: 0.12,
        }
    }
    pub fn sword_thrust() -> Self {
        Self {
            name: "Sword Thrust",
            mass_grams: 1200.0,
            caliber_mm: 0.0,
            velocity_mps: 9.0,
            penetration_rha_mm: 20.0,
            damage: 48.0,
            damage_kind: DamageKind::MeleeThrust,
            ricochet_resistance: 0.55,
        }
    }
    pub fn mace_blunt() -> Self {
        Self {
            name: "Mace Blunt",
            mass_grams: 2200.0,
            caliber_mm: 0.0,
            velocity_mps: 14.0,
            penetration_rha_mm: 8.0,
            damage: 62.0,
            damage_kind: DamageKind::MeleeBlunt,
            ricochet_resistance: 0.30,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImpactOutcome {
    Ricochet { deflected_dir: Vec3, residual_velocity_mps: f32, spark_intensity: f32 },
    Stopped,
    PartialPenetration,
    FullPenetration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerResult {
    pub material_name: &'static str,
    pub thickness_mm: f32,
    /// Physical thickness divided by cos(obliquity).
    pub effective_thickness_mm: f32,
    /// Effective RHA resistance of this layer including durability and obliquity.
    pub rha_resistance_mm: f32,
    pub penetrated: bool,
    pub integrity_after: f32,
    pub velocity_after_mps: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImpactReport {
    pub zone_id: u32,
    pub zone_name: &'static str,
    pub hit_point: Vec3,
    pub hit_normal: Vec3,
    pub obliquity_deg: f32,
    pub effective_thickness_mm: f32,
    pub outcome: ImpactOutcome,
    pub health_damage: f32,
    pub armor_damage: f32,
    pub exit_point: Vec3,
    pub exit_dir: Vec3,
    pub residual_velocity_mps: f32,
    pub spark_intensity: f32,
    pub layer_results: Vec<LayerResult>,
    /// Number of distinct zones the projectile contacted along its path (1 unless it passed through one zone
    /// into another).
    pub zones_hit: u32,
}

// ---------------------------------------------------------------------------------------------------
// Analytical ray/shape intersections in local space (shapes centred at the origin)

fn intersect_box(o: Vec3, d: Vec3, half: Vec3) -> Option<(f32, f32, Vec3)> {
    let h = half.abs().max(Vec3::splat(1e-5));
    let mut tmin = f32::NEG_INFINITY;
    let mut tmax = f32::INFINITY;
    let mut n_axis = 0usize;
    let mut n_sign = 1.0f32;
    for k in 0..3 {
        let ok = match k {
            0 => (o.x, d.x, h.x),
            1 => (o.y, d.y, h.y),
            _ => (o.z, d.z, h.z),
        };
        let (ok, dk, hk) = ok;
        if dk.abs() < 1e-9 {
            if ok.abs() > hk {
                return None;
            }
        } else {
            let inv = 1.0 / dk;
            let mut t1 = (-hk - ok) * inv;
            let mut t2 = (hk - ok) * inv;
            // Entry face normal: if d > 0 the ray enters through the -h plane, otherwise the +h plane.
            let sign = if dk > 0.0 { -1.0 } else { 1.0 };
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            if t1 > tmin {
                tmin = t1;
                n_axis = k;
                n_sign = sign;
            }
            if t2 < tmax {
                tmax = t2;
            }
            if tmin > tmax {
                return None;
            }
        }
    }
    if tmax < 0.0 {
        return None;
    }
    let (t_enter, normal) = if tmin < 0.0 {
        (0.0, -safe_normalize(d, Vec3::Z))
    } else {
        let mut n = Vec3::ZERO;
        n[n_axis] = n_sign;
        (tmin, n)
    };
    Some((t_enter, tmax, normal))
}

fn intersect_sphere(o: Vec3, d: Vec3, radius: f32) -> Option<(f32, f32, Vec3)> {
    let r = radius.abs().max(1e-5);
    let b = 2.0 * o.dot(d);
    let c = o.length_squared() - r * r;
    let disc = b * b - 4.0 * c;
    if disc < 0.0 {
        return None;
    }
    let s = disc.sqrt();
    let t1 = (-b - s) * 0.5;
    let t2 = (-b + s) * 0.5;
    if t2 < 0.0 {
        return None;
    }
    if t1 < 0.0 {
        Some((0.0, t2, -safe_normalize(d, Vec3::Z)))
    } else {
        let p = o + d * t1;
        Some((t1, t2, safe_normalize(p / r, -d)))
    }
}

fn capsule_normal(p: Vec3, half_height: f32, radius: f32) -> Vec3 {
    let cy = p.y.clamp(-half_height, half_height);
    let v = Vec3::new(p.x, p.y - cy, p.z);
    safe_normalize(v / radius.max(1e-5), Vec3::Y)
}

fn intersect_capsule(o: Vec3, d: Vec3, half_height: f32, radius: f32) -> Option<(f32, f32, Vec3)> {
    let h = half_height.abs().max(0.0);
    let r = radius.abs().max(1e-5);
    let mut roots = [0.0f32; 4];
    let mut count = 0usize;

    // Cylindrical side (|y| <= h).
    let a = d.x * d.x + d.z * d.z;
    if a > 1e-10 {
        let b = 2.0 * (o.x * d.x + o.z * d.z);
        let c = o.x * o.x + o.z * o.z - r * r;
        let disc = b * b - 4.0 * a * c;
        if disc >= 0.0 {
            let s = disc.sqrt();
            for t in [(-b - s) / (2.0 * a), (-b + s) / (2.0 * a)] {
                let y = o.y + d.y * t;
                if y >= -h - 1e-4 && y <= h + 1e-4 && count < roots.len() {
                    roots[count] = t;
                    count += 1;
                }
            }
        }
    }

    // End hemispheres.
    for cy in [-h, h] {
        let oy = o.y - cy;
        let b = 2.0 * (o.x * d.x + oy * d.y + o.z * d.z);
        let c = o.x * o.x + oy * oy + o.z * o.z - r * r;
        let disc = b * b - 4.0 * c;
        if disc >= 0.0 {
            let s = disc.sqrt();
            for t in [(-b - s) * 0.5, (-b + s) * 0.5] {
                let y = o.y + d.y * t;
                let valid = if cy >= 0.0 { y >= h - 1e-4 } else { y <= -h + 1e-4 };
                if valid && count < roots.len() {
                    roots[count] = t;
                    count += 1;
                }
            }
        }
    }

    if count == 0 {
        return None;
    }
    let mut t_exit = f32::NEG_INFINITY;
    let mut t_enter = f32::INFINITY;
    for &t in roots.iter().take(count) {
        if t > t_exit {
            t_exit = t;
        }
        if t >= 0.0 && t < t_enter {
            t_enter = t;
        }
    }
    if t_exit < 0.0 {
        return None;
    }
    if t_enter.is_finite() {
        let p = o + d * t_enter;
        Some((t_enter, t_exit, capsule_normal(p, h, r)))
    } else {
        Some((0.0, t_exit, -safe_normalize(d, Vec3::Z)))
    }
}

fn intersect_shape(shape: HitZoneShape, o: Vec3, d: Vec3) -> Option<(f32, f32, Vec3)> {
    match shape {
        HitZoneShape::Box { half_extents } => intersect_box(o, d, half_extents),
        HitZoneShape::Sphere { radius } => intersect_sphere(o, d, radius),
        HitZoneShape::Capsule { half_height, radius } => intersect_capsule(o, d, half_height, radius),
    }
}

fn effective_ricochet_onset(material: &ArmorMaterial, proj: &ProjectileSpec) -> f32 {
    let res = proj.ricochet_resistance.clamp(0.0, 1.0);
    (material.base_ricochet_deg + (res - 0.5) * 28.0).clamp(10.0, 88.0)
}

fn penetration_efficiency(kind: DamageKind, material: &ArmorMaterial) -> f32 {
    let hard = material.hardness_bh > 250.0;
    match kind {
        DamageKind::BallisticAp => 1.0,
        DamageKind::BallisticFmj => 0.80,
        DamageKind::BallisticHollowPoint => 0.50,
        DamageKind::MeleeSlash => if hard { 0.22 } else { 0.62 },
        DamageKind::MeleeThrust => if hard { 0.62 } else { 0.85 },
        DamageKind::MeleeBlunt => 0.22,
    }
}

fn wear_efficiency(kind: DamageKind) -> f32 {
    match kind {
        DamageKind::BallisticAp => 0.90,
        DamageKind::BallisticFmj => 1.00,
        DamageKind::BallisticHollowPoint => 0.80,
        DamageKind::MeleeSlash => 0.55,
        DamageKind::MeleeThrust => 0.85,
        DamageKind::MeleeBlunt => 1.55,
    }
}

fn blunt_transfer(kind: DamageKind) -> f32 {
    match kind {
        DamageKind::BallisticAp => 0.05,
        DamageKind::BallisticFmj => 0.08,
        DamageKind::BallisticHollowPoint => 0.25,
        DamageKind::MeleeSlash => 0.10,
        DamageKind::MeleeThrust => 0.08,
        DamageKind::MeleeBlunt => 0.58,
    }
}

// ---------------------------------------------------------------------------------------------------
// HitboxRig

#[derive(Clone, Debug)]
struct HitCandidate {
    zone: usize,
    t_enter: f32,
    t_exit: f32,
    normal: Vec3,
}

/// A compound articulated hitbox rig with live per-zone world transforms and persistent armor damage.
#[derive(Clone, Debug)]
pub struct HitboxRig {
    pub zones: Vec<HitZone>,
    world_pos: Vec<Vec3>,
    world_rot: Vec<Quat>,
}

impl HitboxRig {
    pub fn new(zones: Vec<HitZone>) -> Self {
        let mut rig = Self { zones, world_pos: Vec::new(), world_rot: Vec::new() };
        rig.refresh_local_transforms();
        rig
    }

    /// Reset every cached world transform to the zone's local transform.
    pub fn refresh_local_transforms(&mut self) {
        self.world_pos.clear();
        self.world_rot.clear();
        for z in &self.zones {
            self.world_pos.push(finite_vec(z.local_pos));
            self.world_rot.push(safe_quat(z.local_rot));
        }
    }

    fn ensure_cache(&mut self) {
        if self.world_pos.len() != self.zones.len() || self.world_rot.len() != self.zones.len() {
            self.refresh_local_transforms();
        }
    }

    pub fn zone_index(&self, id: u32) -> Option<usize> {
        self.zones.iter().position(|z| z.id == id)
    }

    /// Set a live world transform for one zone by id (bone attachment point). Returns false for unknown id.
    pub fn set_zone_transform(&mut self, id: u32, pos: Vec3, rot: Quat) -> bool {
        if !pos.is_finite() {
            return false;
        }
        self.ensure_cache();
        if let Some(i) = self.zone_index(id) {
            self.world_pos[i] = pos;
            self.world_rot[i] = safe_quat(rot);
            true
        } else {
            false
        }
    }

    /// Derive every zone's world transform from a root/bone transform using each zone's local transform.
    pub fn update_from_root(&mut self, root_pos: Vec3, root_rot: Quat) {
        let rp = finite_vec(root_pos);
        let rr = safe_quat(root_rot);
        self.ensure_cache();
        for (i, z) in self.zones.iter().enumerate() {
            self.world_pos[i] = rp + rr * finite_vec(z.local_pos);
            self.world_rot[i] = rr * safe_quat(z.local_rot);
        }
    }

    pub fn zone_world_transform(&self, id: u32) -> Option<(Vec3, Quat)> {
        let i = self.zone_index(id)?;
        Some((*self.world_pos.get(i)?, *self.world_rot.get(i)?))
    }

    pub fn zone_world_pos(&self, id: u32) -> Option<Vec3> {
        let i = self.zone_index(id)?;
        self.world_pos.get(i).copied()
    }

    /// 10-zone articulated medieval knight with hardened plate, chainmail and flesh layers.
    pub fn armored_knight() -> Self {
        let plate = ArmorMaterial::HARDENED_PLATE;
        let steel = ArmorMaterial::ROLLED_STEEL;
        let mail = ArmorMaterial::CHAINMAIL;
        let flesh = ArmorMaterial::FLESH;
        let mk = |id, name, tag, mult, pos: Vec3, shape, layers: Vec<ArmorLayer>| HitZone {
            id,
            name,
            part_tag: tag,
            damage_multiplier: mult,
            local_pos: pos,
            local_rot: Quat::IDENTITY,
            shape,
            layers,
        };
        let zones = vec![
            mk(1, "helmet", 1, 2.4, Vec3::new(0.0, 1.64, 0.0), HitZoneShape::Sphere { radius: 0.145 }, vec![
                ArmorLayer::new(plate, 3.5),
                ArmorLayer::new(mail, 2.5),
                ArmorLayer::new(flesh, 110.0),
            ]),
            mk(2, "gorget", 2, 1.9, Vec3::new(0.0, 1.44, 0.0), HitZoneShape::Capsule { half_height: 0.045, radius: 0.095 }, vec![
                ArmorLayer::new(plate, 2.5),
                ArmorLayer::new(mail, 3.0),
                ArmorLayer::new(flesh, 80.0),
            ]),
            mk(3, "cuirass", 3, 1.0, Vec3::new(0.0, 1.16, 0.0), HitZoneShape::Box { half_extents: Vec3::new(0.235, 0.25, 0.155) }, vec![
                ArmorLayer::new(plate, 4.0),
                ArmorLayer::new(mail, 3.0),
                ArmorLayer::new(flesh, 140.0),
            ]),
            mk(4, "fauld", 4, 1.35, Vec3::new(0.0, 0.87, 0.0), HitZoneShape::Box { half_extents: Vec3::new(0.20, 0.13, 0.14) }, vec![
                ArmorLayer::new(steel, 2.0),
                ArmorLayer::new(mail, 3.0),
                ArmorLayer::new(flesh, 110.0),
            ]),
            mk(5, "pauldron_l", 5, 0.85, Vec3::new(-0.32, 1.38, 0.0), HitZoneShape::Sphere { radius: 0.12 }, vec![
                ArmorLayer::new(plate, 3.0),
                ArmorLayer::new(mail, 2.0),
                ArmorLayer::new(flesh, 85.0),
            ]),
            mk(6, "pauldron_r", 6, 0.85, Vec3::new(0.32, 1.38, 0.0), HitZoneShape::Sphere { radius: 0.12 }, vec![
                ArmorLayer::new(plate, 3.0),
                ArmorLayer::new(mail, 2.0),
                ArmorLayer::new(flesh, 85.0),
            ]),
            mk(7, "arm_l", 7, 0.70, Vec3::new(-0.37, 0.98, 0.02), HitZoneShape::Capsule { half_height: 0.135, radius: 0.06 }, vec![
                ArmorLayer::new(steel, 1.2),
                ArmorLayer::new(mail, 2.0),
                ArmorLayer::new(flesh, 75.0),
            ]),
            mk(8, "arm_r", 8, 0.70, Vec3::new(0.37, 0.98, 0.02), HitZoneShape::Capsule { half_height: 0.135, radius: 0.06 }, vec![
                ArmorLayer::new(steel, 1.2),
                ArmorLayer::new(mail, 2.0),
                ArmorLayer::new(flesh, 75.0),
            ]),
            mk(9, "leg_l", 9, 0.75, Vec3::new(-0.125, 0.48, 0.0), HitZoneShape::Capsule { half_height: 0.19, radius: 0.075 }, vec![
                ArmorLayer::new(steel, 1.5),
                ArmorLayer::new(mail, 2.0),
                ArmorLayer::new(flesh, 95.0),
            ]),
            mk(10, "leg_r", 10, 0.75, Vec3::new(0.125, 0.48, 0.0), HitZoneShape::Capsule { half_height: 0.19, radius: 0.075 }, vec![
                ArmorLayer::new(steel, 1.5),
                ArmorLayer::new(mail, 2.0),
                ArmorLayer::new(flesh, 95.0),
            ]),
        ];
        Self::new(zones)
    }

    /// 9-zone modern tactical operator with ceramic plates and soft Kevlar.
    pub fn tactical_operator() -> Self {
        let ceramic = ArmorMaterial::CERAMIC_COMPOSITE;
        let kevlar = ArmorMaterial::KEVLAR;
        let flesh = ArmorMaterial::FLESH;
        let helmet_mat = ArmorMaterial::HARDENED_PLATE;
        let mk = |id, name, tag, mult, pos: Vec3, shape, layers: Vec<ArmorLayer>| HitZone {
            id,
            name,
            part_tag: tag,
            damage_multiplier: mult,
            local_pos: pos,
            local_rot: Quat::IDENTITY,
            shape,
            layers,
        };
        let limbs = || {
            vec![
                ArmorLayer::new(kevlar, 6.0),
                ArmorLayer::new(flesh, 75.0),
            ]
        };
        let zones = vec![
            mk(1, "helmet", 1, 2.2, Vec3::new(0.0, 1.64, 0.0), HitZoneShape::Sphere { radius: 0.13 }, vec![
                ArmorLayer::new(helmet_mat, 8.0),
                ArmorLayer::new(kevlar, 8.0),
                ArmorLayer::new(flesh, 95.0),
            ]),
            mk(2, "plate_carrier", 2, 1.0, Vec3::new(0.0, 1.22, 0.0), HitZoneShape::Box { half_extents: Vec3::new(0.22, 0.24, 0.13) }, vec![
                ArmorLayer::new(ceramic, 18.0),
                ArmorLayer::new(kevlar, 12.0),
                ArmorLayer::new(flesh, 120.0),
            ]),
            mk(3, "abdomen", 3, 1.25, Vec3::new(0.0, 0.94, 0.0), HitZoneShape::Box { half_extents: Vec3::new(0.18, 0.12, 0.11) }, vec![
                ArmorLayer::new(kevlar, 12.0),
                ArmorLayer::new(flesh, 100.0),
            ]),
            mk(4, "shoulder_l", 4, 0.8, Vec3::new(-0.28, 1.42, 0.0), HitZoneShape::Sphere { radius: 0.09 }, limbs()),
            mk(5, "shoulder_r", 5, 0.8, Vec3::new(0.28, 1.42, 0.0), HitZoneShape::Sphere { radius: 0.09 }, limbs()),
            mk(6, "arm_l", 6, 0.65, Vec3::new(-0.34, 1.06, 0.0), HitZoneShape::Capsule { half_height: 0.14, radius: 0.055 }, limbs()),
            mk(7, "arm_r", 7, 0.65, Vec3::new(0.34, 1.06, 0.0), HitZoneShape::Capsule { half_height: 0.14, radius: 0.055 }, limbs()),
            mk(8, "leg_l", 8, 0.75, Vec3::new(-0.12, 0.48, 0.0), HitZoneShape::Capsule { half_height: 0.20, radius: 0.075 }, limbs()),
            mk(9, "leg_r", 9, 0.75, Vec3::new(0.12, 0.48, 0.0), HitZoneShape::Capsule { half_height: 0.20, radius: 0.075 }, limbs()),
        ];
        Self::new(zones)
    }

    /// 6-zone armored vehicle hull: rolled-steel hull, hardened turret, engine deck, tracks and vision block.
    pub fn armored_vehicle_hull() -> Self {
        let steel = ArmorMaterial::ROLLED_STEEL;
        let plate = ArmorMaterial::HARDENED_PLATE;
        let mk = |id, name, tag, mult, pos: Vec3, shape, layers: Vec<ArmorLayer>| HitZone {
            id,
            name,
            part_tag: tag,
            damage_multiplier: mult,
            local_pos: pos,
            local_rot: Quat::IDENTITY,
            shape,
            layers,
        };
        let zones = vec![
            mk(1, "hull_front", 1, 1.0, Vec3::new(0.0, 0.85, -0.95), HitZoneShape::Box { half_extents: Vec3::new(1.35, 0.42, 0.55) }, vec![
                ArmorLayer::new(steel, 22.0),
                ArmorLayer::new(plate, 8.0),
            ]),
            mk(2, "hull_side_l", 2, 1.1, Vec3::new(-1.12, 0.85, 0.15), HitZoneShape::Box { half_extents: Vec3::new(0.23, 0.42, 0.72) }, vec![
                ArmorLayer::new(steel, 14.0),
            ]),
            mk(3, "hull_side_r", 3, 1.1, Vec3::new(1.12, 0.85, 0.15), HitZoneShape::Box { half_extents: Vec3::new(0.23, 0.42, 0.72) }, vec![
                ArmorLayer::new(steel, 14.0),
            ]),
            mk(4, "turret", 4, 1.5, Vec3::new(0.0, 1.42, 0.05), HitZoneShape::Sphere { radius: 0.48 }, vec![
                ArmorLayer::new(plate, 30.0),
                ArmorLayer::new(steel, 10.0),
            ]),
            mk(5, "engine_deck", 5, 0.9, Vec3::new(0.0, 1.26, 0.78), HitZoneShape::Box { half_extents: Vec3::new(0.82, 0.08, 0.42) }, vec![
                ArmorLayer::new(steel, 10.0),
            ]),
            mk(6, "track_l", 6, 0.6, Vec3::new(-0.98, 0.34, 0.15), HitZoneShape::Capsule { half_height: 0.85, radius: 0.19 }, vec![
                ArmorLayer::new(steel, 8.0),
            ]),
        ];
        Self::new(zones)
    }

    fn layer_result(
        &self,
        zone: usize,
        layer: usize,
        cos_theta: f32,
        rha_resistance: f32,
        penetrated: bool,
        integrity_after: f32,
        velocity_after: f32,
    ) -> LayerResult {
        let l = &self.zones[zone].layers[layer];
        LayerResult {
            material_name: l.material.name,
            thickness_mm: l.thickness_mm.max(0.0),
            effective_thickness_mm: l.thickness_mm.max(0.0) / cos_theta,
            rha_resistance_mm: rha_resistance,
            penetrated,
            integrity_after,
            velocity_after_mps: velocity_after,
        }
    }

    /// Resolve a projectile ray against every zone. Returns `None` when nothing was hit.
    pub fn resolve_impact(
        &mut self,
        origin: Vec3,
        dir: Vec3,
        max_dist: f32,
        proj: &ProjectileSpec,
        seed: u64,
    ) -> Option<ImpactReport> {
        if !origin.is_finite() || !dir.is_finite() || !(max_dist > 0.0) || !max_dist.is_finite() {
            return None;
        }
        if dir.length_squared() <= 1e-12 || !(proj.velocity_mps > 0.0) || !proj.velocity_mps.is_finite() {
            return None;
        }
        let pen_ref = finite_f32(proj.penetration_rha_mm, 0.0).max(0.0);
        if !pen_ref.is_finite() {
            return None;
        }
        self.ensure_cache();
        let origin = origin;
        let dir = dir.normalize();
        let v0 = proj.velocity_mps.max(1e-3);

        let mut hits: Vec<HitCandidate> = Vec::with_capacity(self.zones.len());
        for i in 0..self.zones.len() {
            let center = self.world_pos[i];
            let rot = self.world_rot[i];
            let inv = rot.inverse();
            let lo = inv * (origin - center);
            let ld = inv * dir;
            if let Some((te, tx, n_local)) = intersect_shape(self.zones[i].shape, lo, ld) {
                if tx >= 0.0 && te <= max_dist {
                    let n_world = safe_normalize(rot * n_local, -dir);
                    hits.push(HitCandidate { zone: i, t_enter: te.max(0.0), t_exit: tx, normal: n_world });
                }
            }
        }
        if hits.is_empty() {
            return None;
        }
        hits.sort_by(|a, b| a.t_enter.partial_cmp(&b.t_enter).unwrap_or(Ordering::Equal));

        let mut primary: Option<ImpactReport> = None;
        let mut total_health = 0.0f32;
        let mut total_armor = 0.0f32;
        let mut zones_hit = 0u32;
        let mut velocity = v0;
        let mut current_t = 0.0f32;
        let mut last_exit_point = origin;
        let mut last_exit_dir = dir;
        let mut last_residual = velocity;
        let mut last_spark = 0.0f32;
        let mut final_outcome = ImpactOutcome::FullPenetration;

        for cand in hits {
            if cand.t_enter + 1e-4 < current_t {
                continue;
            }
            let zi = cand.zone;
            let hit_point = origin + dir * cand.t_enter;
            let normal = cand.normal;
            let cos_raw = (-dir.dot(normal)).abs().clamp(0.0, 1.0);
            let obliquity_rad = cos_raw.acos();
            let obliquity_deg = obliquity_rad.to_degrees();
            let cos_theta = obliquity_rad.cos().max(0.05);

            let (zone_id, zone_name, damage_mult, layer_count, total_thickness, outer_material) = {
                let z = &self.zones[zi];
                (
                    z.id,
                    z.name,
                    finite_f32(z.damage_multiplier, 1.0).max(0.0),
                    z.layers.len(),
                    z.total_thickness_mm(),
                    z.layers.first().map(|l| l.material),
                )
            };
            let effective_thickness = total_thickness / cos_theta;

            // ---- Glancing ricochet check ----
            let mut ricochet: Option<(Vec3, f32, f32, f32, Vec<LayerResult>)> = None;
            if let Some(mat) = outer_material {
                let onset = effective_ricochet_onset(&mat, proj);
                if obliquity_deg > onset {
                    let full = mat.full_ricochet_deg.max(onset + 1.0);
                    let ramp = ((obliquity_deg - onset) / (full - onset)).clamp(0.0, 1.0);
                    let dot_dn = dir.dot(normal);
                    let reflected = (dir - normal * (2.0 * dot_dn)).normalize_or_zero();
                    let reflected = if reflected.length_squared() > 0.25 && reflected.dot(normal) > 0.0 {
                        reflected
                    } else {
                        safe_normalize(normal, Vec3::Y)
                    };
                    // Small deterministic tangent jitter from the seed keeps ricochets lively but stable.
                    let jitter = (hash01(seed ^ 0x9E37_79B9_7F4A_7C15) - 0.5) * 2.0 * 0.05 * (0.4 + ramp);
                    let tangent = safe_normalize(
                        normal.cross(if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Y }),
                        Vec3::Z,
                    );
                    let mut deflected = safe_normalize(reflected + tangent * jitter, reflected);
                    if deflected.dot(normal) <= 0.01 {
                        deflected = safe_normalize(reflected + normal * 0.08, normal);
                    }
                    let restitution = ((0.55 - 0.30 * ramp).clamp(0.15, 0.75))
                        * (0.85 + 0.15 * proj.ricochet_resistance.clamp(0.0, 1.0));
                    let residual = (velocity * restitution).max(0.0);
                    let spark = (0.35 + 0.65 * ramp.sqrt()).clamp(0.0, 1.0);

                    // Grazing abrasion on the outer layer.
                    let outer_before = self.zones[zi].layers[0];
                    let loss = (0.012 + 0.045 * ramp * (0.6 + proj.ricochet_resistance.clamp(0.0, 1.0)))
                        .clamp(0.0, 0.25);
                    let integrity_after = (outer_before.integrity.clamp(0.0, 1.0) - loss).max(0.0);
                    self.zones[zi].layers[0].integrity = integrity_after;
                    let l = &self.zones[zi].layers[0];
                    let integrity_scale = 0.35 + 0.65 * outer_before.integrity.clamp(0.0, 1.0);
                    let rha = (l.thickness_mm.max(0.0) / cos_theta) * integrity_scale * l.material.rha_multiplier.max(0.0);
                    let layer_res = vec![LayerResult {
                        material_name: l.material.name,
                        thickness_mm: l.thickness_mm.max(0.0),
                        effective_thickness_mm: l.thickness_mm.max(0.0) / cos_theta,
                        rha_resistance_mm: rha,
                        penetrated: false,
                        integrity_after,
                        velocity_after_mps: residual,
                    }];
                    ricochet = Some((deflected, residual, spark, loss, layer_res));
                }
            }

            if let Some((deflected, residual, spark, loss, layer_res)) = ricochet {
                let health = proj.damage.max(0.0) * damage_mult * (0.03 + 0.05 * spark);
                total_health += health;
                total_armor += loss;
                zones_hit += 1;
                if primary.is_none() {
                    primary = Some(ImpactReport {
                        zone_id,
                        zone_name,
                        hit_point,
                        hit_normal: normal,
                        obliquity_deg,
                        effective_thickness_mm: effective_thickness,
                        outcome: ImpactOutcome::Ricochet {
                            deflected_dir: deflected,
                            residual_velocity_mps: residual,
                            spark_intensity: spark,
                        },
                        health_damage: 0.0,
                        armor_damage: 0.0,
                        exit_point: hit_point,
                        exit_dir: deflected,
                        residual_velocity_mps: residual,
                        spark_intensity: spark,
                        layer_results: layer_res,
                        zones_hit: 0,
                    });
                }
                last_exit_point = hit_point;
                last_exit_dir = deflected;
                last_residual = residual;
                last_spark = spark;
                final_outcome = ImpactOutcome::Ricochet {
                    deflected_dir: deflected,
                    residual_velocity_mps: residual,
                    spark_intensity: spark,
                };
                break;
            }

            // ---- Layer stepping ----
            let mut v = velocity;
            let mut rem_raw = pen_ref * (v / v0).clamp(0.0, 1.0).powf(0.7);
            let mut spall_accum = 0.0f32;
            let mut armor_loss_total = 0.0f32;
            let mut layers_out: Vec<LayerResult> = Vec::with_capacity(layer_count);
            let mut stopped = false;
            let mut any_penetrated = false;

            for li in 0..layer_count {
                let (mat, thickness, integrity_before) = {
                    let l = &self.zones[zi].layers[li];
                    (l.material, finite_f32(l.thickness_mm, 0.0).max(0.0), l.integrity.clamp(0.0, 1.0))
                };
                let integrity_scale = 0.35 + 0.65 * integrity_before;
                let t_eff = (thickness / cos_theta) * integrity_scale;
                let rha = (t_eff * mat.rha_multiplier.max(0.0)).max(0.0);
                let kind_pen = penetration_efficiency(proj.damage_kind, &mat).max(0.01);
                let effective_available = rem_raw * kind_pen;
                let energy_k = (0.5 * (proj.mass_grams.max(0.1) * 0.001) * v.max(0.0) * v.max(0.0) / 2500.0)
                    .clamp(0.35, 1.5);
                let brittle_scale = 0.30 + 0.70 * mat.brittleness.clamp(0.0, 1.0);
                let wear_eff = wear_efficiency(proj.damage_kind);

                let penetrated = rha <= 1e-6 || effective_available >= rha;
                let absorbed = if rha > 1e-6 {
                    if penetrated { (rha / effective_available.max(1e-6)).clamp(0.0, 1.0) } else { (effective_available / rha).clamp(0.0, 1.0) }
                } else {
                    0.0
                };

                let wear = if penetrated {
                    (0.10 + 0.55 * absorbed) * brittle_scale * wear_eff * energy_k
                } else {
                    (0.18 + 0.42 * absorbed) * brittle_scale * wear_eff * energy_k
                };
                let integrity_after = (integrity_before - wear.clamp(0.0, 0.85)).max(0.0);
                self.zones[zi].layers[li].integrity = integrity_after;
                armor_loss_total += integrity_before - integrity_after;
                spall_accum += mat.spall_factor.max(0.0) * absorbed;

                if penetrated {
                    any_penetrated = true;
                    let raw_consumed = if rha > 1e-6 { rha / kind_pen } else { 0.0 };
                    rem_raw = (rem_raw - raw_consumed).max(0.0);
                    let ratio = (rem_raw / pen_ref.max(1e-6)).clamp(0.0, 1.0);
                    let v_after = v0 * ratio.powf(1.0 / 0.7);
                    v = v_after.min(v).max(0.0);
                    layers_out.push(self.layer_result(zi, li, cos_theta, rha, true, integrity_after, v));
                } else {
                    stopped = true;
                    v = 0.0;
                    layers_out.push(self.layer_result(zi, li, cos_theta, rha, false, integrity_after, 0.0));
                    break;
                }
            }

            zones_hit += 1;
            let residual_ratio = (v / v0).clamp(0.0, 1.0);

            if stopped {
                let health_factor = ((spall_accum * 0.35) + blunt_transfer(proj.damage_kind)).clamp(0.0, 1.5);
                let health = proj.damage.max(0.0) * damage_mult * health_factor;
                let spark = 0.12;
                total_health += health;
                total_armor += armor_loss_total;
                if primary.is_none() {
                    let partial = any_penetrated;
                    primary = Some(ImpactReport {
                        zone_id,
                        zone_name,
                        hit_point,
                        hit_normal: normal,
                        obliquity_deg,
                        effective_thickness_mm: effective_thickness,
                        outcome: if partial { ImpactOutcome::PartialPenetration } else { ImpactOutcome::Stopped },
                        health_damage: 0.0,
                        armor_damage: 0.0,
                        exit_point: hit_point,
                        exit_dir: Vec3::ZERO,
                        residual_velocity_mps: 0.0,
                        spark_intensity: spark,
                        layer_results: layers_out,
                        zones_hit: 0,
                    });
                }
                last_exit_point = hit_point;
                last_exit_dir = Vec3::ZERO;
                last_residual = 0.0;
                last_spark = spark;
                final_outcome = if any_penetrated || zones_hit > 1 {
                    ImpactOutcome::PartialPenetration
                } else {
                    ImpactOutcome::Stopped
                };
                break;
            }

            // Fully penetrated all layers of this zone.
            let exit_point = origin + dir * cand.t_exit;
            let health = proj.damage.max(0.0) * damage_mult * (0.35 + 0.65 * residual_ratio);
            let spark = 0.06;
            total_health += health;
            total_armor += armor_loss_total;
            if primary.is_none() {
                primary = Some(ImpactReport {
                    zone_id,
                    zone_name,
                    hit_point,
                    hit_normal: normal,
                    obliquity_deg,
                    effective_thickness_mm: effective_thickness,
                    outcome: ImpactOutcome::FullPenetration,
                    health_damage: 0.0,
                    armor_damage: 0.0,
                    exit_point,
                    exit_dir: dir,
                    residual_velocity_mps: v,
                    spark_intensity: spark,
                    layer_results: layers_out,
                    zones_hit: 0,
                });
            }
            velocity = v;
            current_t = cand.t_exit + 1e-4;
            last_exit_point = exit_point;
            last_exit_dir = dir;
            last_residual = v;
            last_spark = spark;
            final_outcome = ImpactOutcome::FullPenetration;
        }

        let mut report = primary?;
        report.outcome = final_outcome;
        report.health_damage = total_health;
        report.armor_damage = total_armor;
        report.exit_point = last_exit_point;
        report.exit_dir = last_exit_dir;
        report.residual_velocity_mps = last_residual;
        report.spark_intensity = last_spark;
        report.zones_hit = zones_hit;
        Some(report)
    }
}
