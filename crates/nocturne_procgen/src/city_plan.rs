//! Data-driven macro city blueprint and per-cell content generator.
//!
//! The module is completely game-agnostic: every layout decision comes from `CityBlueprint`
//! data (`DistrictDef`, `HighwaySpline`, `RailSpline`, `WaterwaySpline`) and a seed. A blueprint
//! can describe any large open-world city (cyberpunk metropolis, modern capital, harbour town,
//! off-road sprawl); [`CityBlueprint::cyberpunk_metropolis_3km`] is only a preset built from the
//! same generic data types.
//!
//! Per-cell generation is deterministic from `(seed, cell)` and independent of the requested
//! LOD: coarser LODs are strict filtered subsets of the full cell content so streaming LOD bumps
//! never pop geometry or change building identities.

use glam::{Vec2, Vec3};
use nocturne_core::rng::splitmix64;
use nocturne_core::Rng;
pub use nocturne_world::{CellCoord, StreamLod};
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Unique district identifier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DistrictId(pub u16);

/// Generic district zoning archetype.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DistrictKind {
    CorpCore,
    NeonMarket,
    TransitPlaza,
    HarborCanal,
    Megadocks,
    TheStacks,
    CliffSkyway,
    Custom(u16),
}

/// Building massing silhouette vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MassingArchetype {
    SteppedSupertall,
    TwinSkybridge,
    CantileveredMegablock,
    SlopedBladeTower,
    CourtyardMidrise,
    AlleyShopfront,
    SawtoothWarehouse,
    CivicRotunda,
}

impl MassingArchetype {
    pub const ALL: [MassingArchetype; 8] = [
        MassingArchetype::SteppedSupertall,
        MassingArchetype::TwinSkybridge,
        MassingArchetype::CantileveredMegablock,
        MassingArchetype::SlopedBladeTower,
        MassingArchetype::CourtyardMidrise,
        MassingArchetype::AlleyShopfront,
        MassingArchetype::SawtoothWarehouse,
        MassingArchetype::CivicRotunda,
    ];

    /// Stable lower-case name.
    pub const fn name(self) -> &'static str {
        match self {
            MassingArchetype::SteppedSupertall => "stepped_supertall",
            MassingArchetype::TwinSkybridge => "twin_skybridge",
            MassingArchetype::CantileveredMegablock => "cantilevered_megablock",
            MassingArchetype::SlopedBladeTower => "sloped_blade_tower",
            MassingArchetype::CourtyardMidrise => "courtyard_midrise",
            MassingArchetype::AlleyShopfront => "alley_shopfront",
            MassingArchetype::SawtoothWarehouse => "sawtooth_warehouse",
            MassingArchetype::CivicRotunda => "civic_rotunda",
        }
    }
}

/// Ground-floor podium treatment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PodiumStyle {
    RecessedShopfront,
    GrandColonnade,
    CorrugatedShutterBay,
    LoadingDock,
    ElevatedConcourse,
    PlinthGarage,
}

impl PodiumStyle {
    pub const ALL: [PodiumStyle; 6] = [
        PodiumStyle::RecessedShopfront,
        PodiumStyle::GrandColonnade,
        PodiumStyle::CorrugatedShutterBay,
        PodiumStyle::LoadingDock,
        PodiumStyle::ElevatedConcourse,
        PodiumStyle::PlinthGarage,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            PodiumStyle::RecessedShopfront => "recessed_shopfront",
            PodiumStyle::GrandColonnade => "grand_colonnade",
            PodiumStyle::CorrugatedShutterBay => "corrugated_shutter_bay",
            PodiumStyle::LoadingDock => "loading_dock",
            PodiumStyle::ElevatedConcourse => "elevated_concourse",
            PodiumStyle::PlinthGarage => "plinth_garage",
        }
    }
}

/// Main tower shaft facade language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShaftStyle {
    CurtainGlassGrid,
    BrutalistRibs,
    BrickRecessedWindows,
    HabPodCantilever,
    IndustrialCladding,
    TwinFinTower,
}

impl ShaftStyle {
    pub const ALL: [ShaftStyle; 6] = [
        ShaftStyle::CurtainGlassGrid,
        ShaftStyle::BrutalistRibs,
        ShaftStyle::BrickRecessedWindows,
        ShaftStyle::HabPodCantilever,
        ShaftStyle::IndustrialCladding,
        ShaftStyle::TwinFinTower,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            ShaftStyle::CurtainGlassGrid => "curtain_glass_grid",
            ShaftStyle::BrutalistRibs => "brutalist_ribs",
            ShaftStyle::BrickRecessedWindows => "brick_recessed_windows",
            ShaftStyle::HabPodCantilever => "hab_pod_cantilever",
            ShaftStyle::IndustrialCladding => "industrial_cladding",
            ShaftStyle::TwinFinTower => "twin_fin_tower",
        }
    }
}

/// Roof / skyline crown treatment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CrownStyle {
    AntennaSpire,
    HelipadDeck,
    BillboardFrame,
    CoolingTowers,
    SlopedGlassCrown,
    MechanicalPenthouse,
}

impl CrownStyle {
    pub const ALL: [CrownStyle; 6] = [
        CrownStyle::AntennaSpire,
        CrownStyle::HelipadDeck,
        CrownStyle::BillboardFrame,
        CrownStyle::CoolingTowers,
        CrownStyle::SlopedGlassCrown,
        CrownStyle::MechanicalPenthouse,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            CrownStyle::AntennaSpire => "antenna_spire",
            CrownStyle::HelipadDeck => "helipad_deck",
            CrownStyle::BillboardFrame => "billboard_frame",
            CrownStyle::CoolingTowers => "cooling_towers",
            CrownStyle::SlopedGlassCrown => "sloped_glass_crown",
            CrownStyle::MechanicalPenthouse => "mechanical_penthouse",
        }
    }
}

/// Data-driven district definition.
#[derive(Clone, Debug, PartialEq)]
pub struct DistrictDef {
    pub id: DistrictId,
    pub kind: DistrictKind,
    pub name: String,
    /// Closed CCW/CW polygon in world XZ metres (`[x, z]`).
    pub polygon_xz: Vec<[f32; 2]>,
    pub min_height_m: f32,
    pub max_height_m: f32,
    pub parcel_width_range: [f32; 2],
    pub parcel_depth_range: [f32; 2],
    pub weathering_range: [f32; 2],
    pub prop_density: f32,
    pub sign_density: f32,
    pub day_traffic_weight: f32,
    pub massing_weights: Vec<(MassingArchetype, f32)>,
    pub material_palette: Vec<String>,
    pub accent_colors: Vec<[f32; 3]>,
}

impl DistrictDef {
    /// Point-in-polygon test in XZ (inclusive of the boundary).
    pub fn contains_xz(&self, x: f32, z: f32) -> bool {
        point_in_polygon(x, z, &self.polygon_xz)
    }
}

/// One control point on a road spline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplineWaypoint {
    pub pos: Vec3,
    pub width_m: f32,
    pub bank_rad: f32,
    pub speed_limit_kmh: f32,
}

/// Road classification tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RoadTier {
    RingExpressway,
    ElevatedSkyway,
    ArterialBoulevard,
    LocalStreet,
    ServiceAlley,
}

impl RoadTier {
    pub const fn name(self) -> &'static str {
        match self {
            RoadTier::RingExpressway => "ring_expressway",
            RoadTier::ElevatedSkyway => "elevated_skyway",
            RoadTier::ArterialBoulevard => "arterial_boulevard",
            RoadTier::LocalStreet => "local_street",
            RoadTier::ServiceAlley => "service_alley",
        }
    }

    /// Whether this tier is kept at `CellLod::Mid` and above.
    pub const fn is_major(self) -> bool {
        matches!(
            self,
            RoadTier::RingExpressway | RoadTier::ElevatedSkyway | RoadTier::ArterialBoulevard
        )
    }
}

/// One drivable node (intersection, ramp junction or roundabout point) in a [`RoadGraph`].
#[derive(Clone, Debug, PartialEq)]
pub struct RoadNode {
    pub id: u32,
    pub pos: Vec3,
    pub is_signalized: bool,
    pub is_roundabout: bool,
    pub district: DistrictId,
    /// Indices into [`RoadGraph::edges`] incident on this node.
    pub connected_edges: Vec<u32>,
}

/// One drivable road segment between two [`RoadNode`]s.
#[derive(Clone, Debug, PartialEq)]
pub struct RoadEdge {
    pub id: u32,
    pub from: u32,
    pub to: u32,
    pub tier: RoadTier,
    pub lanes_per_dir: u8,
    pub width_m: f32,
    pub speed_limit_kmh: f32,
    pub length_m: f32,
    /// Intermediate centreline points between `from` and `to` (excluding the two node positions).
    pub waypoints: Vec<Vec3>,
}

/// Engine-generic drivable road network graph derived from a [`CityBlueprint`]'s highway and street
/// splines, split at real geometric intersections and ramp connections.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoadGraph {
    pub nodes: Vec<RoadNode>,
    pub edges: Vec<RoadEdge>,
    pub total_road_km: f32,
}

impl RoadGraph {
    /// Number of nodes with three or more incident edges (real T / cross intersections).
    pub fn intersection_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| n.connected_edges.len() >= 3)
            .count()
    }
}

/// Sampled road / rail / waterway state at one point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplineSample {
    pub t: f32,
    pub pos: Vec3,
    pub tangent: Vec3,
    pub right: Vec3,
    pub elevation: f32,
    pub bank_rad: f32,
    pub curvature: f32,
    pub speed_limit_kmh: f32,
    pub width_m: f32,
    pub is_bridge: bool,
    pub is_tunnel: bool,
}

/// Road or elevated expressway spline with Catmull-Rom sampling.
#[derive(Clone, Debug, PartialEq)]
pub struct HighwaySpline {
    pub id: u32,
    pub name: String,
    pub tier: RoadTier,
    pub lanes_per_dir: u8,
    pub closed_loop: bool,
    pub elevated_clearance_m: f32,
    pub waypoints: Vec<SplineWaypoint>,
}

impl HighwaySpline {
    /// Evaluate the spline at normalised parameter `t` (`0..1`, wraps when closed).
    pub fn sample(&self, t: f32) -> SplineSample {
        let pts: Vec<Vec3> = self.waypoints.iter().map(|w| w.pos).collect();
        self.sample_with_pts(&pts, t)
    }

    /// Sample the spline at roughly uniform arc-length intervals `step_m` (defaults to 8 m if
    /// the step is invalid).
    pub fn sample_uniform(&self, step_m: f32) -> Vec<SplineSample> {
        let pts: Vec<Vec3> = self.waypoints.iter().map(|w| w.pos).collect();
        let ts = spline_uniform_params(&pts, self.closed_loop, step_m);
        ts.into_iter()
            .map(|t| self.sample_with_pts(&pts, t))
            .collect()
    }

    /// Ground contact positions for viaduct/bridge pillars, spaced ~28 m along bridge sections.
    pub fn pillar_positions(&self) -> Vec<Vec3> {
        let samples = self.sample_uniform(7.0);
        pillars_from_samples(&samples, 28.0)
    }

    /// Width, bank and speed limit interpolated at `t`.
    fn waypoint_blend(&self, n: usize, t: f32) -> (f32, f32, f32) {
        if self.waypoints.is_empty() {
            return (8.0, 0.0, 60.0);
        }
        if n < 2 {
            let w = &self.waypoints[0];
            return (w.width_m, w.bank_rad, w.speed_limit_kmh);
        }
        let t = sanitize_t(t, self.closed_loop);
        let (i, j, u) = segment_indices(n, self.closed_loop, t);
        let a = &self.waypoints[i];
        let b = &self.waypoints[j];
        (
            lerp(a.width_m, b.width_m, u),
            lerp(a.bank_rad, b.bank_rad, u),
            lerp(a.speed_limit_kmh, b.speed_limit_kmh, u),
        )
    }

    fn sample_with_pts(&self, pts: &[Vec3], t: f32) -> SplineSample {
        let t = sanitize_t(t, self.closed_loop);
        if pts.is_empty() {
            return SplineSample {
                t: 0.0,
                pos: Vec3::ZERO,
                tangent: Vec3::NEG_Z,
                right: Vec3::X,
                elevation: 0.0,
                bank_rad: 0.0,
                curvature: 0.0,
                speed_limit_kmh: 60.0,
                width_m: 8.0,
                is_bridge: false,
                is_tunnel: false,
            };
        }
        let (pos, tangent) = spline_eval(pts, self.closed_loop, t);
        let right = right_from_tangent(tangent);
        let curvature = spline_curvature(pts, self.closed_loop, t);
        let (mut width_m, mut bank_rad, mut speed_limit_kmh) =
            self.waypoint_blend(pts.len(), t);
        if !width_m.is_finite() || width_m <= 0.0 {
            width_m = 8.0;
        }
        if !bank_rad.is_finite() {
            bank_rad = 0.0;
        }
        if !speed_limit_kmh.is_finite() || speed_limit_kmh <= 0.0 {
            speed_limit_kmh = 60.0;
        }
        let elevation = if pos.y.is_finite() { pos.y } else { 0.0 };
        SplineSample {
            t,
            pos,
            tangent,
            right,
            elevation,
            bank_rad,
            curvature,
            speed_limit_kmh,
            width_m,
            is_bridge: elevation >= 4.5,
            is_tunnel: elevation <= -2.5,
        }
    }
}

/// Elevated rail viaduct spline with named stations.
#[derive(Clone, Debug, PartialEq)]
pub struct RailSpline {
    pub id: u32,
    pub name: String,
    pub closed_loop: bool,
    pub accent_color: [f32; 3],
    pub waypoints: Vec<Vec3>,
    /// Normalised spline parameter and station label.
    pub station_ts: Vec<(f32, String)>,
}

impl RailSpline {
    /// Evaluate the rail centreline at normalised parameter `t`.
    pub fn sample(&self, t: f32) -> SplineSample {
        let t = sanitize_t(t, self.closed_loop);
        let (pos, tangent) = spline_eval(&self.waypoints, self.closed_loop, t);
        let right = right_from_tangent(tangent);
        let curvature = spline_curvature(&self.waypoints, self.closed_loop, t);
        let elevation = if pos.y.is_finite() { pos.y } else { 0.0 };
        SplineSample {
            t,
            pos,
            tangent,
            right,
            elevation,
            bank_rad: (curvature * 14.0).clamp(-0.15, 0.15),
            curvature,
            speed_limit_kmh: 160.0,
            width_m: 3.6,
            is_bridge: elevation >= 4.5,
            is_tunnel: elevation <= -2.5,
        }
    }

    /// Sample the rail spline at roughly uniform arc-length intervals.
    pub fn sample_uniform(&self, step_m: f32) -> Vec<SplineSample> {
        let ts = spline_uniform_params(&self.waypoints, self.closed_loop, step_m);
        ts.into_iter().map(|t| self.sample(t)).collect()
    }

    /// Ground contact positions for rail viaduct pillars (~26 m spacing on elevated runs).
    pub fn pillar_positions(&self) -> Vec<Vec3> {
        let samples = self.sample_uniform(6.5);
        pillars_from_samples(&samples, 26.0)
    }

    /// World positions and names of the declared stations.
    pub fn station_positions(&self) -> Vec<(Vec3, String)> {
        self.station_ts
            .iter()
            .map(|(t, name)| {
                let p = self.sample(if t.is_finite() { *t } else { 0.0 });
                (p.pos, name.clone())
            })
            .collect()
    }
}

/// One sampled point on a waterway centerline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterwaySample {
    pub pos: Vec3,
    pub tangent_xz: [f32; 2],
    pub right_xz: [f32; 2],
    pub width_m: f32,
}

/// Winding waterway / canal centerline with per-waypoint channel width.
#[derive(Clone, Debug, PartialEq)]
pub struct WaterwaySpline {
    pub id: u32,
    pub name: String,
    pub water_y: f32,
    /// `(centerline point, full channel width in metres)`.
    pub waypoints: Vec<(Vec3, f32)>,
}

impl WaterwaySpline {
    /// Evaluate centerline position and channel width at `t` in `0..1`.
    pub fn sample(&self, t: f32) -> (Vec3, f32) {
        let n = self.waypoints.len();
        if n == 0 {
            return (Vec3::new(0.0, self.water_y, 0.0), 12.0);
        }
        if n == 1 {
            return (Vec3::new(self.waypoints[0].0.x, self.water_y, self.waypoints[0].0.z), self.waypoints[0].1.max(1.0));
        }
        let pts: Vec<Vec3> = self
            .waypoints
            .iter()
            .map(|(p, _)| Vec3::new(p.x, self.water_y, p.z))
            .collect();
        let t = sanitize_t(t, false);
        let (pos, _) = spline_eval(&pts, false, t);
        let (i, j, u) = segment_indices(n, false, t);
        let w = lerp(self.waypoints[i].1, self.waypoints[j].1, u).max(1.0);
        (pos, if w.is_finite() { w } else { 12.0 })
    }

    /// Sample the canal at roughly uniform arc-length intervals.
    pub fn sample_uniform(&self, step_m: f32) -> Vec<WaterwaySample> {
        let n = self.waypoints.len();
        if n == 0 {
            return Vec::new();
        }
        let pts: Vec<Vec3> = self
            .waypoints
            .iter()
            .map(|(p, _)| Vec3::new(p.x, self.water_y, p.z))
            .collect();
        if n == 1 {
            let w = self.waypoints[0].1.max(1.0);
            return vec![WaterwaySample {
                pos: pts[0],
                tangent_xz: [1.0, 0.0],
                right_xz: [0.0, 1.0],
                width_m: w,
            }];
        }
        let ts = spline_uniform_params(&pts, false, step_m);
        let mut out = Vec::with_capacity(ts.len());
        for t in ts {
            let (pos, tan) = spline_eval(&pts, false, t);
            let (_, width_m) = self.sample(t);
            let dir = if tan.x.abs() + tan.z.abs() > 1.0e-5 {
                let l = (tan.x * tan.x + tan.z * tan.z).sqrt();
                [tan.x / l, tan.z / l]
            } else {
                [0.0, -1.0]
            };
            out.push(WaterwaySample {
                pos,
                tangent_xz: dir,
                right_xz: [-dir[1], dir[0]],
                width_m,
            });
        }
        out
    }

    /// Detect bridge crossings of this waterway with roads and elevated rail lines.
    pub fn detect_crossings(
        &self,
        highways: &[HighwaySpline],
        rails: &[RailSpline],
    ) -> Vec<BridgeCrossing> {
        let water = self.sample_uniform(6.0);
        if water.len() < 2 {
            return Vec::new();
        }
        let mut candidates: Vec<((u8, u32), BridgeCrossing)> = Vec::new();

        for highway in highways {
            let samples = highway.sample_uniform(6.0);
            for w in samples.windows(2) {
                let ra = Vec2::new(w[0].pos.x, w[0].pos.z);
                let rb = Vec2::new(w[1].pos.x, w[1].pos.z);
                let rdir = normalize_xz(rb - ra);
                let width_m = 0.5 * (w[0].width_m + w[1].width_m);
                let deck_y = 0.5 * (w[0].pos.y + w[1].pos.y);
                for ws in water.windows(2) {
                    let ca = Vec2::new(ws[0].pos.x, ws[0].pos.z);
                    let cb = Vec2::new(ws[1].pos.x, ws[1].pos.z);
                    if let Some((p, _t, u)) = segment_intersection_2d(ra, rb, ca, cb) {
                        let water_width = lerp(ws[0].width_m, ws[1].width_m, u);
                        let wt = normalize_xz(cb - ca);
                        let cross = (rdir.x * wt.y - rdir.y * wt.x).abs();
                        let span_m = (water_width / cross.max(0.30)).clamp(water_width, water_width * 5.0);
                        let kind = match highway.tier {
                            RoadTier::RingExpressway | RoadTier::ElevatedSkyway => {
                                BridgeKind::Suspension
                            }
                            _ => BridgeKind::UrbanArch,
                        };
                        let crossing = BridgeCrossing {
                            pos: Vec3::new(p.x, self.water_y, p.y),
                            dir_xz: [rdir.x, rdir.y],
                            span_m,
                            width_m,
                            deck_y,
                            kind,
                        };
                        push_unique_crossing(&mut candidates, (0, highway.id), crossing);
                    }
                }
            }
        }

        for rail in rails {
            let samples = rail.sample_uniform(6.0);
            for w in samples.windows(2) {
                let ra = Vec2::new(w[0].pos.x, w[0].pos.z);
                let rb = Vec2::new(w[1].pos.x, w[1].pos.z);
                let rdir = normalize_xz(rb - ra);
                let width_m = 4.0;
                let deck_y = 0.5 * (w[0].pos.y + w[1].pos.y);
                for ws in water.windows(2) {
                    let ca = Vec2::new(ws[0].pos.x, ws[0].pos.z);
                    let cb = Vec2::new(ws[1].pos.x, ws[1].pos.z);
                    if let Some((p, _t, u)) = segment_intersection_2d(ra, rb, ca, cb) {
                        let water_width = lerp(ws[0].width_m, ws[1].width_m, u);
                        let wt = normalize_xz(cb - ca);
                        let cross = (rdir.x * wt.y - rdir.y * wt.x).abs();
                        let span_m = (water_width / cross.max(0.30)).clamp(water_width, water_width * 5.0);
                        let crossing = BridgeCrossing {
                            pos: Vec3::new(p.x, self.water_y, p.y),
                            dir_xz: [rdir.x, rdir.y],
                            span_m,
                            width_m,
                            deck_y,
                            kind: BridgeKind::TrussRailRoad,
                        };
                        push_unique_crossing(&mut candidates, (1, rail.id), crossing);
                    }
                }
            }
        }

        let mut out: Vec<BridgeCrossing> = candidates.into_iter().map(|(_, c)| c).collect();
        out.sort_by(|a, b| {
            a.pos
                .x
                .total_cmp(&b.pos.x)
                .then_with(|| a.pos.z.total_cmp(&b.pos.z))
                .then_with(|| bridge_kind_rank(a.kind).cmp(&bridge_kind_rank(b.kind)))
        });
        out
    }
}

fn bridge_kind_rank(k: BridgeKind) -> u8 {
    match k {
        BridgeKind::Suspension => 0,
        BridgeKind::TrussRailRoad => 1,
        BridgeKind::UrbanArch => 2,
    }
}

fn push_unique_crossing(
    list: &mut Vec<((u8, u32), BridgeCrossing)>,
    key: (u8, u32),
    crossing: BridgeCrossing,
) {
    for (k, existing) in list.iter() {
        if *k == key {
            let dx = existing.pos.x - crossing.pos.x;
            let dz = existing.pos.z - crossing.pos.z;
            if dx * dx + dz * dz < 18.0 * 18.0 {
                return;
            }
        }
    }
    list.push((key, crossing));
}

/// Structural family for automatic waterway crossings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BridgeKind {
    Suspension,
    TrussRailRoad,
    UrbanArch,
}

/// Automatically detected road/rail bridge over a waterway.
#[derive(Clone, Debug, PartialEq)]
pub struct BridgeCrossing {
    pub pos: Vec3,
    pub dir_xz: [f32; 2],
    pub span_m: f32,
    pub width_m: f32,
    pub deck_y: f32,
    pub kind: BridgeKind,
}

/// A single parcel building with full massing/material identity.
#[derive(Clone, Debug, PartialEq)]
pub struct ParcelBuilding {
    pub building_id: u64,
    pub center_xz: [f32; 2],
    pub size_xz: [f32; 2],
    pub yaw: f32,
    pub height_m: f32,
    pub district: DistrictId,
    pub massing: MassingArchetype,
    pub podium: PodiumStyle,
    pub shaft: ShaftStyle,
    pub crown: CrownStyle,
    pub primary_material: String,
    pub accent_material: String,
    pub albedo_tint: [f32; 3],
    pub weathering: f32,
    pub occupancy_seed: u32,
    /// Offset from blue hour (hours) so buildings wake up organically block-by-block.
    pub emissive_dusk_offset_hr: f32,
    pub has_skybridge_to: Option<Vec3>,
}

/// Sampled road/rail/viaduct chunk clipped to one cell.
#[derive(Clone, Debug, PartialEq)]
pub struct RoadChunk {
    pub spline_id: u32,
    pub name: String,
    pub tier: RoadTier,
    pub lanes_per_dir: u8,
    pub deck_width_m: f32,
    pub centerline: Vec<Vec3>,
    pub pillar_positions: Vec<Vec3>,
    pub is_bridge: bool,
    pub is_tunnel: bool,
    pub is_rail: bool,
    pub speed_limit_kmh: f32,
}

/// Semantic prop placement slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropSlotKind {
    CurbCorner,
    ShopThreshold,
    AlleyWallHigh,
    ViaductPier,
    HighwayShoulder,
    DockYard,
    WaterfrontBollard,
    StreetLamp,
    TrafficSignal,
}

/// One deterministic prop placement slot.
#[derive(Clone, Debug, PartialEq)]
pub struct PropSlot {
    pub pos: Vec3,
    pub yaw: f32,
    pub kind: PropSlotKind,
    pub district: DistrictId,
    pub seed: u32,
}

/// Semantic sign / poster / gantry placement vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SignSlotKind {
    BladeNeon,
    FasciaBoard,
    RooftopMonolith,
    EyeLevelPoster,
    WallStencil,
    HighwayExitGantry,
}

/// One deterministic sign placement slot.
#[derive(Clone, Debug, PartialEq)]
pub struct SignSlot {
    pub pos: Vec3,
    pub yaw: f32,
    pub size_m: [f32; 2],
    pub kind: SignSlotKind,
    pub district: DistrictId,
    pub accent_rgb: [f32; 3],
    pub label_hint: String,
    pub seed: u32,
}

/// City streaming LOD (loaded cells only; no `Unloaded` state).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CellLod {
    Far,
    Mid,
    Near,
}

impl CellLod {
    /// Convert from the streamer LOD vocabulary; `Unloaded` maps to `None`.
    pub fn from_stream_lod(lod: StreamLod) -> Option<Self> {
        match lod {
            StreamLod::Unloaded => None,
            StreamLod::Far => Some(CellLod::Far),
            StreamLod::Mid => Some(CellLod::Mid),
            StreamLod::Near => Some(CellLod::Near),
        }
    }
}

/// All deterministic content of one city cell at a requested LOD.
#[derive(Clone, Debug, PartialEq)]
pub struct CityCellPlan {
    pub cell: CellCoord,
    pub lod: CellLod,
    pub dominant_district: DistrictId,
    pub buildings: Vec<ParcelBuilding>,
    pub road_chunks: Vec<RoadChunk>,
    pub rail_chunks: Vec<RoadChunk>,
    pub bridges: Vec<BridgeCrossing>,
    pub prop_slots: Vec<PropSlot>,
    pub sign_slots: Vec<SignSlot>,
}

/// Smooth 24-hour dynamic atmosphere and emissive schedule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CityTimeOfDayState {
    pub sun_elevation_rad: f32,
    pub sun_azimuth_rad: f32,
    pub streetlamp_intensity: f32,
    pub sign_emissive_scale: f32,
    pub window_lit_fraction: f32,
    pub volumetric_ambient_scale: f32,
    pub traffic_density_scale: f32,
    pub sky_horizon_glow: [f32; 3],
    pub sky_horizon_intensity: f32,
    pub lut_cyber_noir_weight: f32,
    pub lut_golden_dusk_weight: f32,
}

/// Evaluate the generic 24-hour city atmosphere schedule. Values wrap cleanly modulo 24 h;
/// invalid inputs fall back to noon.
pub fn evaluate_city_time_of_day(hour_0_to_24: f32) -> CityTimeOfDayState {
    let h = if hour_0_to_24.is_finite() {
        hour_0_to_24.rem_euclid(24.0)
    } else {
        12.0
    };

    // Solar arc: sunrise ~06:00, zenith 12:00, sunset ~18:00.
    let day_phase = TAU * (h - 6.0) / 24.0;
    let sun_elevation_rad = 1.18 * day_phase.sin();
    let sun_azimuth_rad = TAU * (h - 6.0) / 24.0;

    // Lamps ramp up through golden dusk into blue hour (16:54..19:06) and fade out 05:30..07:00.
    let lamp_up = smoothstep(16.5, 18.8, h);
    let lamp_down = 1.0 - smoothstep(5.5, 7.0, h);
    let streetlamp_intensity = lamp_up.max(lamp_down).clamp(0.0, 1.0);

    let sign_emissive_scale = 0.22 + 0.78 * streetlamp_intensity;
    let volumetric_ambient_scale = 0.85 - 0.73 * streetlamp_intensity;

    // Daytime plateau from 05:45..08:00 ramp in and 18:30..21:00 ramp out.
    let day = smoothstep(5.75, 8.0, h) * (1.0 - smoothstep(18.5, 21.0, h));
    let evening_windows = periodic_bump(h, 20.5, 6.0) * 0.72;
    let morning_windows = periodic_bump(h, 8.0, 2.2) * 0.28;
    let window_lit_fraction = (0.07 + evening_windows + morning_windows).clamp(0.0, 1.0);

    // Traffic: 0.38 late night, 1.0 midday, 1.25 dusk rush with a small morning peak.
    let dusk_rush = periodic_bump(h, 17.5, 2.0);
    let morning_rush = periodic_bump(h, 8.0, 1.8);
    let traffic_density_scale =
        (0.38 + 0.62 * day + 0.25 * dusk_rush + 0.12 * morning_rush).clamp(0.0, 2.0);

    let golden = periodic_bump(h, 17.5, 2.75);
    let noir = periodic_bump(h, 23.0, 5.5);

    let day_col = [0.55, 0.72, 0.95];
    let golden_col = [1.0, 0.45, 0.16];
    let night_col = [0.12, 0.10, 0.28];
    let w_day = (1.0 - golden) * day;
    let w_night = (1.0 - golden) * (1.0 - day);
    let sky_horizon_glow = [
        day_col[0] * w_day + golden_col[0] * golden + night_col[0] * w_night,
        day_col[1] * w_day + golden_col[1] * golden + night_col[1] * w_night,
        day_col[2] * w_day + golden_col[2] * golden + night_col[2] * w_night,
    ];
    let sky_horizon_intensity = (0.30 + 0.30 * day + 0.95 * golden).clamp(0.0, 2.0);

    CityTimeOfDayState {
        sun_elevation_rad,
        sun_azimuth_rad,
        streetlamp_intensity,
        sign_emissive_scale,
        window_lit_fraction,
        volumetric_ambient_scale,
        traffic_density_scale,
        sky_horizon_glow,
        sky_horizon_intensity,
        lut_cyber_noir_weight: noir.clamp(0.0, 1.0),
        lut_golden_dusk_weight: golden.clamp(0.0, 1.0),
    }
}

/// Data-driven macro city blueprint.
#[derive(Clone, Debug, PartialEq)]
pub struct CityBlueprint {
    pub seed: u64,
    pub name: String,
    pub size_m: f32,
    pub cell_size_m: f32,
    pub origin_xz: [f32; 2],
    pub districts: Vec<DistrictDef>,
    pub highways: Vec<HighwaySpline>,
    /// Surface internal streets, embankment boulevards, roundabouts and highway ramps.
    pub streets: Vec<HighwaySpline>,
    pub rails: Vec<RailSpline>,
    pub waterways: Vec<WaterwaySpline>,
    caches: Caches,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Caches {
    exclusion_roads: Vec<ExclusionSeg>,
    exclusion_rails: Vec<ExclusionSeg>,
    exclusion_water: Vec<ExclusionSeg>,
    exclusion_grid: BTreeMap<(i32, i32), Vec<ExclusionSeg>>,
    water_segs: Vec<WaterCacheSeg>,
    road_samples: Vec<Vec<SplineSample>>,
    street_samples: Vec<Vec<SplineSample>>,
    rail_samples: Vec<Vec<SplineSample>>,
    water_samples: Vec<Vec<WaterwaySample>>,
    road_pillars: Vec<Vec<Vec3>>,
    rail_pillars: Vec<Vec<Vec3>>,
    street_chunks: BTreeMap<CellCoord, Vec<RoadChunk>>,
    bridges: Vec<BridgeCrossing>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ExclusionSeg {
    a: Vec2,
    b: Vec2,
    half_width: f32,
    circle: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WaterCacheSeg {
    a: Vec2,
    b: Vec2,
    width: f32,
}

#[derive(Clone, Copy, Debug)]
struct LocalLayout {
    min_x: f32,
    max_x: f32,
    min_z: f32,
    max_z: f32,
    center_x: f32,
    center_z: f32,
    corridor_h_w: f32,
    corridor_v_w: f32,
    vertical_alley: bool,
    blocks_x: [(f32, f32); 2],
    blocks_z: [(f32, f32); 2],
}

const ROAD_BUILDING_CLEARANCE: f32 = 1.8;
const RAIL_BUILDING_CLEARANCE: f32 = 3.5;
const WATER_BUILDING_CLEARANCE: f32 = 4.5;
const SAMPLE_STEP_M: f32 = 6.0;
const EXCLUSION_BUCKET_M: f32 = 80.0;
const EXCLUSION_RADIUS_PAD: f32 = 56.0;

impl CityBlueprint {
    /// Construct a blueprint and precompute spline samples, exclusion corridors and automatic
    /// bridge crossings. `origin_xz` is the minimum corner of the city in world metres.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_origin(
        seed: u64,
        name: impl Into<String>,
        size_m: f32,
        cell_size_m: f32,
        origin_xz: [f32; 2],
        districts: Vec<DistrictDef>,
        highways: Vec<HighwaySpline>,
        rails: Vec<RailSpline>,
        waterways: Vec<WaterwaySpline>,
    ) -> Self {
        let size_m = if size_m.is_finite() && size_m > 1.0 { size_m } else { 3000.0 };
        let cell_size_m = if cell_size_m.is_finite() && cell_size_m > 1.0 {
            cell_size_m.min(size_m)
        } else {
            125.0
        };
        let origin_xz = if origin_xz[0].is_finite() && origin_xz[1].is_finite() {
            origin_xz
        } else {
            [-size_m * 0.5, -size_m * 0.5]
        };
        let caches = build_caches(
            size_m,
            cell_size_m,
            origin_xz,
            &highways,
            &[],
            &rails,
            &waterways,
        );
        Self {
            seed,
            name: name.into(),
            size_m,
            cell_size_m,
            origin_xz,
            districts,
            highways,
            streets: Vec::new(),
            rails,
            waterways,
            caches,
        }
    }

    /// Attach an explicit network of internal streets / ramps to this blueprint and rebuild caches.
    pub fn with_streets(mut self, streets: Vec<HighwaySpline>) -> Self {
        self.streets = streets;
        self.rebuild_caches();
        self
    }

    /// Construct a centred blueprint covering `[-size/2, +size/2]` in X and Z.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        seed: u64,
        name: impl Into<String>,
        size_m: f32,
        cell_size_m: f32,
        districts: Vec<DistrictDef>,
        highways: Vec<HighwaySpline>,
        rails: Vec<RailSpline>,
        waterways: Vec<WaterwaySpline>,
    ) -> Self {
        let size = if size_m.is_finite() && size_m > 1.0 { size_m } else { 3000.0 };
        Self::new_with_origin(
            seed,
            name,
            size,
            cell_size_m,
            [-size * 0.5, -size * 0.5],
            districts,
            highways,
            rails,
            waterways,
        )
    }

    /// Recompute cached spline samples, exclusions and bridge crossings after mutating public
    /// blueprint data.
    pub fn rebuild_caches(&mut self) {
        self.caches = build_caches(
            self.size_m,
            self.cell_size_m,
            self.origin_xz,
            &self.highways,
            &self.streets,
            &self.rails,
            &self.waterways,
        );
    }

    /// Grid dimensions `(nx, nz)`.
    pub fn grid_dimensions(&self) -> (i32, i32) {
        let nx = (self.size_m / self.cell_size_m).ceil().max(1.0) as i32;
        (nx, nx)
    }

    /// Cell world rectangle as `([min_x, min_z], [max_x, max_z])`.
    pub fn cell_rect(&self, cell: CellCoord) -> ([f32; 2], [f32; 2]) {
        let min_x = self.origin_xz[0] + cell.x as f32 * self.cell_size_m;
        let min_z = self.origin_xz[1] + cell.z as f32 * self.cell_size_m;
        (
            [min_x, min_z],
            [min_x + self.cell_size_m, min_z + self.cell_size_m],
        )
    }

    /// Cell containing a world XZ position, or `None` outside the blueprint extent.
    pub fn cell_for_world_xz(&self, x: f32, z: f32) -> Option<CellCoord> {
        if !x.is_finite() || !z.is_finite() {
            return None;
        }
        let (nx, nz) = self.grid_dimensions();
        let cx = ((x - self.origin_xz[0]) / self.cell_size_m).floor() as i32;
        let cz = ((z - self.origin_xz[1]) / self.cell_size_m).floor() as i32;
        if cx >= 0 && cz >= 0 && cx < nx && cz < nz {
            Some(CellCoord::new(cx, cz))
        } else {
            None
        }
    }

    /// Look up a district definition by id.
    pub fn district_by_id(&self, id: DistrictId) -> Option<&DistrictDef> {
        self.districts.iter().find(|d| d.id == id)
    }

    /// District containing a world XZ point (first matching district in blueprint order).
    pub fn district_id_at(&self, x: f32, z: f32) -> Option<DistrictId> {
        self.districts
            .iter()
            .find(|d| d.contains_xz(x, z))
            .map(|d| d.id)
    }

    /// All automatic waterway bridge crossings detected for the blueprint.
    pub fn bridge_crossings(&self) -> &[BridgeCrossing] {
        &self.caches.bridges
    }

    /// Alias for [`CityBlueprint::bridge_crossings`].
    pub fn bridges(&self) -> &[BridgeCrossing] {
        &self.caches.bridges
    }

    /// Clone of all automatically detected waterway bridge crossings.
    pub fn detect_bridge_crossings(&self) -> Vec<BridgeCrossing> {
        self.caches.bridges.clone()
    }

    /// Dominant district of a cell, sampled on a 4x4 grid inside the cell rectangle.
    pub fn dominant_district_for_cell(&self, cell: CellCoord) -> DistrictId {
        if self.districts.is_empty() {
            return DistrictId(0);
        }
        let (min, max) = self.cell_rect(cell);
        let mut counts = vec![0u32; self.districts.len()];
        for iz in 0..4 {
            for ix in 0..4 {
                let fx = (ix as f32 + 0.5) / 4.0;
                let fz = (iz as f32 + 0.5) / 4.0;
                let x = lerp(min[0], max[0], fx);
                let z = lerp(min[1], max[1], fz);
                if let Some(d) = self.districts.iter().position(|d| d.contains_xz(x, z)) {
                    counts[d] += 1;
                }
            }
        }
        let mut best = 0usize;
        let mut best_count = 0u32;
        for (i, c) in counts.iter().enumerate() {
            if *c > best_count {
                best_count = *c;
                best = i;
            }
        }
        if best_count > 0 {
            return self.districts[best].id;
        }
        // Fallback: nearest district polygon centroid to the cell centre.
        let cx = 0.5 * (min[0] + max[0]);
        let cz = 0.5 * (min[1] + max[1]);
        let mut best_dist = f32::INFINITY;
        let mut best_id = self.districts[0].id;
        for d in &self.districts {
            let (mut sx, mut sz, mut n) = (0.0f32, 0.0f32, 0usize);
            for p in &d.polygon_xz {
                if p[0].is_finite() && p[1].is_finite() {
                    sx += p[0];
                    sz += p[1];
                    n += 1;
                }
            }
            if n == 0 {
                continue;
            }
            let dx = sx / n as f32 - cx;
            let dz = sz / n as f32 - cz;
            let dist = dx * dx + dz * dz;
            if dist < best_dist {
                best_dist = dist;
                best_id = d.id;
            }
        }
        best_id
    }

    /// Generate the deterministic content for one cell at the requested LOD.
    pub fn generate_cell(&self, cell: CellCoord, lod: CellLod) -> CityCellPlan {
        let (nx, nz) = self.grid_dimensions();
        let dominant = self.dominant_district_for_cell(cell);
        if cell.x < 0 || cell.z < 0 || cell.x >= nx || cell.z >= nz {
            return CityCellPlan {
                cell,
                lod,
                dominant_district: dominant,
                buildings: Vec::new(),
                road_chunks: Vec::new(),
                rail_chunks: Vec::new(),
                bridges: Vec::new(),
                prop_slots: Vec::new(),
                sign_slots: Vec::new(),
            };
        }

        let fallback;
        let district = match self.district_by_id(dominant) {
            Some(d) => d,
            None => {
                fallback = fallback_district(dominant);
                &fallback
            }
        };
        let (min, max) = self.cell_rect(cell);
        let layout = self.local_layout(cell, district.kind);

        // ---- Buildings (canonical full cell; filtered by LOD afterwards) ----
        let mut all_buildings = Vec::new();
        let mut rng_build = Rng::new(cell_rng_seed(self.seed, cell, 0xB01D));
        let occupancy = occupancy_probability(district.kind);
        let mut block_idx = 0usize;
        for iz in 0..2 {
            for ix in 0..2 {
                let (bx0, bx1) = layout.blocks_x[ix];
                let (bz0, bz1) = layout.blocks_z[iz];
                let occupied = rng_build.chance(occupancy);
                if !occupied || bx1 - bx0 < 8.0 || bz1 - bz0 < 8.0 {
                    block_idx += 1;
                    continue;
                }
                let block_w = bx1 - bx0;
                let block_d = bz1 - bz0;
                let massing = weighted_massing(&district.massing_weights, &mut rng_build);
                let podium = choose_static(podium_options(massing), &mut rng_build)
                    .unwrap_or(PodiumStyle::RecessedShopfront);
                let shaft = choose_static(shaft_options(massing), &mut rng_build)
                    .unwrap_or(ShaftStyle::CurtainGlassGrid);
                let crown = choose_static(crown_options(massing), &mut rng_build)
                    .unwrap_or(CrownStyle::MechanicalPenthouse);

                let palette = &district.material_palette;
                let p_idx = if palette.is_empty() { 0 } else { rng_build.index(palette.len()) };
                let primary_material = palette
                    .get(p_idx)
                    .cloned()
                    .unwrap_or_else(|| "concrete_gritty".to_string());
                let accent_material = if palette.len() > 1 {
                    let off = 1 + rng_build.index(palette.len() - 1);
                    palette[(p_idx + off) % palette.len()].clone()
                } else {
                    primary_material.clone()
                };

                let min_h = sanitize_height_min(district.min_height_m);
                let max_h = sanitize_height_max(district.max_height_m, min_h);
                let frac = match massing {
                    MassingArchetype::SteppedSupertall => rng_build.range(0.55, 1.0),
                    MassingArchetype::TwinSkybridge => rng_build.range(0.45, 0.92),
                    MassingArchetype::CantileveredMegablock => rng_build.range(0.35, 0.85),
                    MassingArchetype::SlopedBladeTower => rng_build.range(0.45, 0.95),
                    MassingArchetype::CourtyardMidrise => rng_build.range(0.15, 0.55),
                    MassingArchetype::AlleyShopfront => rng_build.range(0.0, 0.28),
                    MassingArchetype::SawtoothWarehouse => rng_build.range(0.0, 0.32),
                    MassingArchetype::CivicRotunda => rng_build.range(0.20, 0.60),
                };
                let base_h = (min_h + (max_h - min_h) * frac).clamp(min_h, max_h);
                // Keep low-rise archetypes genuinely low so they can stand directly beside supertalls.
                let type_cap = match massing {
                    MassingArchetype::AlleyShopfront => 30.0,
                    MassingArchetype::SawtoothWarehouse => 34.0,
                    MassingArchetype::CourtyardMidrise => 70.0,
                    MassingArchetype::CivicRotunda => 130.0,
                    _ => max_h,
                };
                let height_m = base_h.min(type_cap.clamp(min_h, max_h)).max(min_h);

                let w_range = sanitize_pair(district.parcel_width_range, 16.0, 36.0);
                let d_range = sanitize_pair(district.parcel_depth_range, 14.0, 32.0);
                let fill = match district.kind {
                    DistrictKind::CorpCore => 0.84,
                    DistrictKind::NeonMarket => 0.86,
                    DistrictKind::TransitPlaza => 0.84,
                    DistrictKind::HarborCanal => 0.84,
                    DistrictKind::Megadocks => 0.86,
                    DistrictKind::TheStacks => 0.86,
                    DistrictKind::CliffSkyway => 0.84,
                    DistrictKind::Custom(_) => 0.78,
                };
                let aspect_w = ((w_range[0] + w_range[1]) / (d_range[0] + d_range[1]).max(1.0)).clamp(0.80, 1.25);
                let max_w = (block_w * fill * aspect_w).clamp(4.0, block_w * 0.88);
                let max_d = (block_d * fill / aspect_w).clamp(4.0, block_d * 0.88);
                let mass_scale = match massing {
                    MassingArchetype::SlopedBladeTower => rng_build.range(0.84, 0.98),
                    MassingArchetype::SteppedSupertall => rng_build.range(0.86, 1.0),
                    MassingArchetype::TwinSkybridge => rng_build.range(0.88, 1.0),
                    MassingArchetype::CantileveredMegablock => rng_build.range(0.88, 1.0),
                    MassingArchetype::CivicRotunda => rng_build.range(0.78, 0.94),
                    MassingArchetype::CourtyardMidrise => rng_build.range(0.80, 0.96),
                    MassingArchetype::AlleyShopfront => rng_build.range(0.82, 0.98),
                    MassingArchetype::SawtoothWarehouse => rng_build.range(0.80, 0.96),
                };
                let world_w = (rng_build.range(max_w * 0.74, max_w) * mass_scale).clamp(4.0, max_w);
                let world_d = (rng_build.range(max_d * 0.74, max_d) * mass_scale).clamp(4.0, max_d);
                let rotate = rng_build.chance(0.25);
                let yaw_roll = rng_build.f32();
                let yaw = if rotate {
                    if yaw_roll < 0.5 { FRAC_PI_2 } else { -FRAC_PI_2 }
                } else if yaw_roll < 0.5 {
                    0.0
                } else {
                    PI
                };
                let slack_x = ((block_w - world_w) * 0.5).max(0.0);
                let slack_z = ((block_d - world_d) * 0.5).max(0.0);
                let mut cx = 0.5 * (bx0 + bx1) + rng_build.range(-0.16 * slack_x, 0.16 * slack_x);
                let mut cz = 0.5 * (bz0 + bz1) + rng_build.range(-0.16 * slack_z, 0.16 * slack_z);
                // Front each parcel onto the street sidewalks (leaving rear setback / courtyards)
                // so every street is a real, tight urban canyon instead of wide empty aprons.
                let dir_x = if bx1 <= layout.center_x { 1.0f32 } else { -1.0 };
                let dir_z = if bz1 <= layout.center_z { 1.0f32 } else { -1.0 };
                let gap_x = 0.15 + 1.35 * rng_build.f32();
                let gap_z = 0.15 + 1.35 * rng_build.f32();
                let clearance_x = ROAD_BUILDING_CLEARANCE + gap_x;
                let clearance_z = ROAD_BUILDING_CLEARANCE + gap_z;
                let edge_x = if dir_x > 0.0 { bx1 } else { bx0 };
                let edge_z = if dir_z > 0.0 { bz1 } else { bz0 };
                let front_x = cx + dir_x * world_w * 0.5;
                let front_z = cz + dir_z * world_d * 0.5;
                let shift_x = ((edge_x * dir_x - clearance_x) - front_x * dir_x).max(0.0);
                let shift_z = ((edge_z * dir_z - clearance_z) - front_z * dir_z).max(0.0);
                cx += dir_x * shift_x;
                cz += dir_z * shift_z;

                let weather = sanitize_pair(district.weathering_range, 0.1, 0.8);
                let weathering = rng_build.range(weather[0], weather[1]).clamp(0.0, 1.0);
                let albedo_tint = tint_from_palette(
                    &district.accent_colors,
                    &mut rng_build,
                );
                let occupancy_seed = rng_build.next_u32();
                let phase_bias = (cell.x as f32 * 0.017 + cell.z as f32 * 0.013).sin() * 0.25;
                let emissive_dusk_offset_hr =
                    (rng_build.range(-0.75, 1.25) + phase_bias).clamp(-1.2, 1.8);

                // If a road / rail / canal exclusion clips the full parcel, step the footprint down
                // instead of leaving the whole block empty.
                let mut chosen: Option<(f32, f32, f32, f32)> = None;
                let mut shrink = 1.0f32;
                for _ in 0..5 {
                    let ww = (world_w * shrink).max(4.5);
                    let wd = (world_d * shrink).max(4.5);
                    let (lw, ld) = if rotate { (wd, ww) } else { (ww, wd) };
                    let radius = 0.5 * (lw * lw + ld * ld).sqrt();
                    let blocked = self.external_circle_blocked(cx, cz, radius)
                        || self.street_footprint_blocked(cx, cz, lw * 0.5, ld * 0.5, yaw);
                    if !blocked {
                        chosen = Some((ww, wd, lw, ld));
                        break;
                    }
                    shrink *= 0.72;
                }
                if let Some((ww, wd, local_w, local_d)) = chosen {
                    all_buildings.push(ParcelBuilding {
                        building_id: make_building_id(self.seed, cell, block_idx),
                        center_xz: [cx, cz],
                        size_xz: [local_w, local_d],
                        yaw,
                        height_m,
                        district: district.id,
                        massing,
                        podium,
                        shaft,
                        crown,
                        primary_material,
                        accent_material,
                        albedo_tint,
                        weathering,
                        occupancy_seed,
                        emissive_dusk_offset_hr,
                        has_skybridge_to: None,
                    });
                    let _ = (ww, wd);
                }
                block_idx += 1;
            }
        }

        // Link a subset of neighbouring tall buildings with skybridges.
        self.link_skybridges(&mut all_buildings);

        let buildings: Vec<ParcelBuilding> = match lod {
            CellLod::Far => all_buildings
                .into_iter()
                .filter(|b| b.height_m >= 38.0)
                .collect(),
            _ => all_buildings,
        };

        // ---- Roads / rail / bridges ----
        let mut road_chunks = Vec::new();
        let mut rail_chunks = Vec::new();
        let mut cell_bridges = Vec::new();

        if lod != CellLod::Far {
            for (idx, highway) in self.highways.iter().enumerate() {
                let keep = match lod {
                    CellLod::Far => false,
                    CellLod::Mid => highway.tier.is_major(),
                    CellLod::Near => true,
                };
                if !keep {
                    continue;
                }
                let samples = &self.caches.road_samples[idx];
                let pillars = &self.caches.road_pillars[idx];
                append_chunks(
                    &mut road_chunks,
                    highway.id,
                    &highway.name,
                    highway.tier,
                    highway.lanes_per_dir,
                    false,
                    samples,
                    pillars,
                    min,
                    max,
                );
            }
            for (idx, rail) in self.rails.iter().enumerate() {
                let samples = &self.caches.rail_samples[idx];
                let pillars = &self.caches.rail_pillars[idx];
                append_chunks(
                    &mut rail_chunks,
                    rail.id,
                    &rail.name,
                    RoadTier::ElevatedSkyway,
                    1,
                    true,
                    samples,
                    pillars,
                    min,
                    max,
                );
            }
            cell_bridges = self
                .caches
                .bridges
                .iter()
                .filter(|b| {
                    b.pos.x >= min[0]
                        && b.pos.x < max[0]
                        && b.pos.z >= min[1]
                        && b.pos.z < max[1]
                })
                .cloned()
                .collect();
        }

        if lod != CellLod::Far {
            if self.streets.is_empty() {
                if lod == CellLod::Near {
                    add_local_street_chunks(&mut road_chunks, cell, &layout);
                }
            } else if let Some(chunks) = self.caches.street_chunks.get(&cell) {
                for c in chunks {
                    if lod == CellLod::Near || c.tier.is_major() {
                        road_chunks.push(c.clone());
                    }
                }
            }
        }

        let prop_slots = if lod == CellLod::Near {
            self.generate_props_near(cell, district, &layout, &buildings, &road_chunks, &rail_chunks)
        } else {
            Vec::new()
        };
        let sign_slots = if lod == CellLod::Near {
            self.generate_signs_near(cell, district, &layout, &buildings)
        } else {
            Vec::new()
        };

        CityCellPlan {
            cell,
            lod,
            dominant_district: dominant,
            buildings,
            road_chunks,
            rail_chunks,
            bridges: cell_bridges,
            prop_slots,
            sign_slots,
        }
    }

    /// Built-in data-driven preset: a 3 km x 3 km seven-district cyberpunk metropolis, outer
    /// winding ring expressway, elevated inner skyway, two elevated Mag-Rail loops with four
    /// stations, a winding southern harbor canal with automatically detected bridges, and three
    /// arterial boulevards.
    pub fn cyberpunk_metropolis_3km(seed: u64) -> Self {
        let districts = cyberpunk_districts();
        let highways = cyberpunk_highways();
        let rails = cyberpunk_rails();
        let waterways = cyberpunk_waterways();
        let streets = cyberpunk_streets(&districts, &highways, &waterways);
        Self::new(
            seed,
            "Cyberpunk Metropolis 3km",
            3000.0,
            125.0,
            districts,
            highways,
            rails,
            waterways,
        )
        .with_streets(streets)
    }

    fn point_blocked(&self, x: f32, z: f32, radius: f32) -> bool {
        if !x.is_finite() || !z.is_finite() || !radius.is_finite() {
            return true;
        }
        let p = Vec2::new(x, z);
        if radius <= EXCLUSION_RADIUS_PAD {
            let key = (
                (x / EXCLUSION_BUCKET_M).floor() as i32,
                (z / EXCLUSION_BUCKET_M).floor() as i32,
            );
            if let Some(bucket) = self.caches.exclusion_grid.get(&key) {
                for seg in bucket {
                    if point_segment_distance(p, seg.a, seg.b) <= radius + seg.half_width {
                        return true;
                    }
                }
            }
            return false;
        }
        for seg in &self.caches.exclusion_roads {
            if point_segment_distance(p, seg.a, seg.b) <= radius + seg.half_width {
                return true;
            }
        }
        for seg in &self.caches.exclusion_rails {
            if point_segment_distance(p, seg.a, seg.b) <= radius + seg.half_width {
                return true;
            }
        }
        for seg in &self.caches.exclusion_water {
            if point_segment_distance(p, seg.a, seg.b) <= radius + seg.half_width {
                return true;
            }
        }
        false
    }

    fn external_circle_blocked(&self, x: f32, z: f32, radius: f32) -> bool {
        let p = Vec2::new(x, z);
        if radius <= EXCLUSION_RADIUS_PAD {
            let key = (
                (x / EXCLUSION_BUCKET_M).floor() as i32,
                (z / EXCLUSION_BUCKET_M).floor() as i32,
            );
            if let Some(bucket) = self.caches.exclusion_grid.get(&key) {
                for seg in bucket {
                    if seg.circle && point_segment_distance(p, seg.a, seg.b) <= radius + seg.half_width {
                        return true;
                    }
                }
            }
            return false;
        }
        for seg in self
            .caches
            .exclusion_roads
            .iter()
            .chain(self.caches.exclusion_rails.iter())
            .chain(self.caches.exclusion_water.iter())
        {
            if seg.circle && point_segment_distance(p, seg.a, seg.b) <= radius + seg.half_width {
                return true;
            }
        }
        false
    }

    fn street_footprint_blocked(&self, cx: f32, cz: f32, hx: f32, hz: f32, yaw: f32) -> bool {
        let radius = (hx * hx + hz * hz).sqrt();
        if radius > EXCLUSION_RADIUS_PAD {
            for seg in &self.caches.exclusion_roads {
                if !seg.circle && segment_hits_oriented_box(seg.a, seg.b, cx, cz, hx, hz, yaw, seg.half_width) {
                    return true;
                }
            }
            return false;
        }
        let key = (
            (cx / EXCLUSION_BUCKET_M).floor() as i32,
            (cz / EXCLUSION_BUCKET_M).floor() as i32,
        );
        if let Some(bucket) = self.caches.exclusion_grid.get(&key) {
            for seg in bucket {
                if !seg.circle && segment_hits_oriented_box(seg.a, seg.b, cx, cz, hx, hz, yaw, seg.half_width) {
                    return true;
                }
            }
        }
        false
    }

    /// Build the drivable [`RoadGraph`] for this blueprint from its highways and internal streets.
    pub fn road_graph(&self) -> RoadGraph {
        build_road_graph(self)
    }

    fn link_skybridges(&self, buildings: &mut [ParcelBuilding]) {
        let n = buildings.len();
        if n < 2 {
            return;
        }
        for i in 0..n {
            let want = matches!(buildings[i].massing, MassingArchetype::TwinSkybridge)
                || (i + buildings[i].building_id as usize) % 2 == 0;
            if !want || buildings[i].height_m < 24.0 || buildings[i].has_skybridge_to.is_some() {
                continue;
            }
            let mut best: Option<(usize, f32)> = None;
            for j in 0..n {
                if i == j || buildings[j].height_m < 24.0 {
                    continue;
                }
                let dx = buildings[j].center_xz[0] - buildings[i].center_xz[0];
                let dz = buildings[j].center_xz[1] - buildings[i].center_xz[1];
                let d2 = dx * dx + dz * dz;
                if d2 >= 36.0 && d2 <= 92.0 * 92.0 {
                    let d = d2.sqrt();
                    if best.map_or(true, |(bj, bd)| d < bd || (d == bd && j < bj)) {
                        best = Some((j, d));
                    }
                }
            }
            if let Some((j, _)) = best {
                let tx = buildings[j].center_xz[0];
                let tz = buildings[j].center_xz[1];
                let ty = buildings[i].height_m.min(buildings[j].height_m) * 0.55;
                buildings[i].has_skybridge_to = Some(Vec3::new(tx, ty, tz));
            }
        }
    }

    fn local_layout(&self, cell: CellCoord, kind: DistrictKind) -> LocalLayout {
        let (min, max) = self.cell_rect(cell);
        let min_x = min[0];
        let min_z = min[1];
        let max_x = max[0];
        let max_z = max[1];
        let center_x = 0.5 * (min_x + max_x);
        let center_z = 0.5 * (min_z + max_z);
        let cw = self.cell_size_m;
        let margin = (cw * 0.018).clamp(1.5, 4.0);
        let mut corridor_h_w = (cw * 0.056).clamp(4.0, 9.0);
        let mut vertical_alley = false;
        let mut corridor_v_w = (cw * 0.048).clamp(3.5, 8.0);
        let mut grid_streets_found = false;
        if !self.streets.is_empty() {
            if let Some(chunks) = self.caches.street_chunks.get(&cell) {
                let mut h_w = None;
                let mut v_w = None;
                let mut v_alley = false;
                for c in chunks {
                    if c.spline_id < 100_000 || c.spline_id >= 200_000 {
                        continue;
                    }
                    let (Some(a), Some(b)) = (c.centerline.first(), c.centerline.last()) else {
                        continue;
                    };
                    if (b.x - a.x).abs() >= (b.z - a.z).abs() {
                        h_w = Some(c.deck_width_m.max(3.0));
                    } else {
                        v_w = Some(c.deck_width_m.max(3.0));
                        v_alley = c.tier == RoadTier::ServiceAlley;
                    }
                }
                if h_w.is_some() || v_w.is_some() {
                    corridor_h_w = h_w.unwrap_or(corridor_h_w);
                    corridor_v_w = v_w.unwrap_or(corridor_v_w);
                    vertical_alley = v_alley;
                    grid_streets_found = true;
                }
            }
        }
        if !grid_streets_found {
            let alley_hash = splitmix64(
                self.seed
                    ^ ((cell.x as u32 as u64) << 32)
                    ^ (cell.z as u32 as u64)
                    ^ (kind_tag(kind) << 8)
                    ^ 0x5EED_A11E,
            );
            let roll = ((alley_hash >> 40) as f32) / 16_777_216.0;
            vertical_alley = match kind {
                DistrictKind::TheStacks
                | DistrictKind::NeonMarket
                | DistrictKind::HarborCanal => roll < 0.60,
                _ => roll < 0.15,
            };
            corridor_v_w = if vertical_alley {
                (cw * 0.036).clamp(3.0, 6.0)
            } else {
                (cw * 0.048).clamp(3.5, 8.0)
            };
        }
        let inner_min_x = min_x + margin;
        let inner_max_x = max_x - margin;
        let inner_min_z = min_z + margin;
        let inner_max_z = max_z - margin;
        let blocks_x = [
            (inner_min_x, center_x - corridor_v_w * 0.5),
            (center_x + corridor_v_w * 0.5, inner_max_x),
        ];
        let blocks_z = [
            (inner_min_z, center_z - corridor_h_w * 0.5),
            (center_z + corridor_h_w * 0.5, inner_max_z),
        ];
        LocalLayout {
            min_x,
            max_x,
            min_z,
            max_z,
            center_x,
            center_z,
            corridor_h_w,
            corridor_v_w,
            vertical_alley,
            blocks_x,
            blocks_z,
        }
    }

    fn generate_props_near(
        &self,
        cell: CellCoord,
        district: &DistrictDef,
        layout: &LocalLayout,
        buildings: &[ParcelBuilding],
        road_chunks: &[RoadChunk],
        rail_chunks: &[RoadChunk],
    ) -> Vec<PropSlot> {
        let mut props: Vec<PropSlot> = Vec::new();
        let mut rng = Rng::new(cell_rng_seed(self.seed, cell, 0x9A0F));
        let density = district.prop_density.clamp(0.1, 1.5);
        let mut push = |props: &mut Vec<PropSlot>,
                        rng: &mut Rng,
                        pos: Vec3,
                        yaw: f32,
                        kind: PropSlotKind| {
            if !pos.is_finite() {
                return;
            }
            let did = self
                .district_id_at(pos.x, pos.z)
                .unwrap_or(district.id);
            props.push(PropSlot {
                pos,
                yaw: if yaw.is_finite() { yaw } else { 0.0 },
                kind,
                district: did,
                seed: rng.next_u32(),
            });
        };

        // Viaduct / rail piers from elevated spline chunks.
        for chunk in road_chunks.iter().chain(rail_chunks.iter()) {
            for &p in &chunk.pillar_positions {
                push(
                    &mut props,
                    &mut rng,
                    Vec3::new(p.x, 0.0, p.z),
                    0.0,
                    PropSlotKind::ViaductPier,
                );
            }
        }

        // Highway shoulders and lamp posts along major roads.
        for chunk in road_chunks {
            if chunk.is_rail
                || matches!(chunk.tier, RoadTier::LocalStreet | RoadTier::ServiceAlley)
            {
                continue;
            }
            let cl = &chunk.centerline;
            for (i, pair) in cl.windows(2).enumerate() {
                let a = pair[0];
                let b = pair[1];
                let dx = b.x - a.x;
                let dz = b.z - a.z;
                let len = (dx * dx + dz * dz).sqrt();
                if len < 0.5 || !len.is_finite() {
                    continue;
                }
                let tx = dx / len;
                let tz = dz / len;
                let rx = -tz;
                let rz = tx;
                let mx = 0.5 * (a.x + b.x);
                let mz = 0.5 * (a.z + b.z);
                let my = 0.5 * (a.y + b.y);
                if i % 4 == 0 {
                    let side = if (i / 4) % 2 == 0 { 1.0 } else { -1.0 };
                    if rng.chance(0.55 * density) {
                        let off = chunk.deck_width_m * 0.5 + 1.3;
                        let pos = Vec3::new(mx + rx * side * off, my, mz + rz * side * off);
                        if my > 2.0 || !point_in_buildings(pos.x, pos.z, buildings, 0.4) {
                            push(
                                &mut props,
                                &mut rng,
                                pos,
                                atan2_yaw(tx, tz),
                                PropSlotKind::HighwayShoulder,
                            );
                        }
                    }
                    if rng.chance(0.65 * density) {
                        let side = if (i / 4) % 2 == 0 { -1.0 } else { 1.0 };
                        let off = chunk.deck_width_m * 0.5 + 0.6;
                        let pos = Vec3::new(mx + rx * side * off, my, mz + rz * side * off);
                        if my > 2.0 || !point_in_buildings(pos.x, pos.z, buildings, 0.4) {
                            push(
                                &mut props,
                                &mut rng,
                                pos,
                                atan2_yaw(-tx, -tz),
                                PropSlotKind::StreetLamp,
                            );
                        }
                    }
                }
            }
        }

        // Waterfront bollards and dock yards beside cached canal samples in this cell.
        for (wi, waterway) in self.waterways.iter().enumerate() {
            let samples = &self.caches.water_samples[wi];
            for (i, s) in samples.iter().enumerate() {
                if i % 3 != 0 {
                    continue;
                }
                if s.pos.x < layout.min_x
                    || s.pos.x > layout.max_x
                    || s.pos.z < layout.min_z
                    || s.pos.z > layout.max_z
                {
                    continue;
                }
                if rng.chance(0.72 * density) {
                    let side = if rng.chance(0.5) { 1.0 } else { -1.0 };
                    let off = s.width_m * 0.5 + 0.9;
                    let px = s.pos.x + s.right_xz[0] * side * off;
                    let pz = s.pos.z + s.right_xz[1] * side * off;
                    if !point_in_buildings(px, pz, buildings, 0.5) {
                        push(
                            &mut props,
                            &mut rng,
                            Vec3::new(px, 0.0, pz),
                            0.0,
                            PropSlotKind::WaterfrontBollard,
                        );
                    }
                }
            }
            let _ = waterway;
        }

        if matches!(
            district.kind,
            DistrictKind::Megadocks | DistrictKind::HarborCanal
        ) {
            for _ in 0..4 {
                let px = rng.range(layout.min_x + 4.0, layout.max_x - 4.0);
                let pz = rng.range(layout.min_z + 4.0, layout.max_z - 4.0);
                if point_in_buildings(px, pz, buildings, 1.0)
                    || self.point_blocked(px, pz, 0.8)
                {
                    continue;
                }
                if rng.chance(0.6 * density) {
                    let yaw = rng.range(0.0, TAU);
                    push(
                        &mut props,
                        &mut rng,
                        Vec3::new(px, 0.0, pz),
                        yaw,
                        PropSlotKind::DockYard,
                    );
                }
            }
        }

        // Local street lamps, curb corners, traffic signals, alley walls and shop thresholds.
        if layout.corridor_h_w > 0.5 {
            for k in 0..4 {
                let fx = (k as f32 + 0.5) / 4.0;
                let x = lerp(layout.min_x, layout.max_x, fx);
                let side = if k % 2 == 0 { 1.0 } else { -1.0 };
                let z = layout.center_z + side * (layout.corridor_h_w * 0.5 + 0.7);
                if rng.chance(0.65 * density) && !point_in_buildings(x, z, buildings, 0.4) {
                    push(
                        &mut props,
                        &mut rng,
                        Vec3::new(x, 0.0, z),
                        if side > 0.0 { 0.0 } else { PI },
                        PropSlotKind::StreetLamp,
                    );
                }
            }
            for k in 0..4 {
                let fz = (k as f32 + 0.5) / 4.0;
                let z = lerp(layout.min_z, layout.max_z, fz);
                let side = if k % 2 == 0 { 1.0 } else { -1.0 };
                let x = layout.center_x + side * (layout.corridor_v_w * 0.5 + 0.7);
                if rng.chance(0.6 * density) && !point_in_buildings(x, z, buildings, 0.4) {
                    push(
                        &mut props,
                        &mut rng,
                        Vec3::new(x, 0.0, z),
                        if side > 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
                        PropSlotKind::StreetLamp,
                    );
                }
            }
        }

        for iz in 0..2 {
            for ix in 0..2 {
                let (bx0, bx1) = layout.blocks_x[ix];
                let (bz0, bz1) = layout.blocks_z[iz];
                let px = if ix == 0 {
                    bx1 + layout.corridor_v_w * 0.5 - 0.8
                } else {
                    bx0 - layout.corridor_v_w * 0.5 + 0.8
                };
                let pz = if iz == 0 {
                    bz1 + layout.corridor_h_w * 0.5 - 0.8
                } else {
                    bz0 - layout.corridor_h_w * 0.5 + 0.8
                };
                // Keep the curb corner at the corner of the cross intersection.
                let corner_x = if ix == 0 {
                    layout.center_x - layout.corridor_v_w * 0.5 - 0.6
                } else {
                    layout.center_x + layout.corridor_v_w * 0.5 + 0.6
                };
                let corner_z = if iz == 0 {
                    layout.center_z - layout.corridor_h_w * 0.5 - 0.6
                } else {
                    layout.center_z + layout.corridor_h_w * 0.5 + 0.6
                };
                let _ = (px, pz);
                if !point_in_buildings(corner_x, corner_z, buildings, 0.3) {
                    push(
                        &mut props,
                        &mut rng,
                        Vec3::new(corner_x, 0.0, corner_z),
                        atan2_yaw(layout.center_x - corner_x, layout.center_z - corner_z),
                        PropSlotKind::CurbCorner,
                    );
                }
                if rng.chance(0.65 * density) {
                    let sx = if ix == 0 { -1.0 } else { 1.0 };
                    let sz = if iz == 0 { -1.0 } else { 1.0 };
                    let tx = layout.center_x + sx * (layout.corridor_v_w * 0.5 + 0.9);
                    let tz = layout.center_z + sz * (layout.corridor_h_w * 0.5 + 0.9);
                    if !point_in_buildings(tx, tz, buildings, 0.3) {
                        push(
                            &mut props,
                            &mut rng,
                            Vec3::new(tx, 0.0, tz),
                            atan2_yaw(layout.center_x - tx, layout.center_z - tz),
                            PropSlotKind::TrafficSignal,
                        );
                    }
                }
            }
        }

        if layout.vertical_alley {
            for k in 0..3 {
                let z = lerp(layout.min_z + 8.0, layout.max_z - 8.0, (k as f32 + 0.5) / 3.0);
                let side = if k % 2 == 0 { 1.0 } else { -1.0 };
                let x = layout.center_x + side * (layout.corridor_v_w * 0.5 + 0.25);
                if !point_in_buildings(x, z, buildings, 0.2) {
                    push(
                        &mut props,
                        &mut rng,
                        Vec3::new(x, 0.0, z),
                        if side > 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 },
                        PropSlotKind::AlleyWallHigh,
                    );
                }
            }
        }

        for b in buildings {
            if rng.chance(0.6 * density) {
                let sign = if b.center_xz[1] < layout.center_z { 1.0 } else { -1.0 };
                let (hw, hd) = building_world_half_extents(b);
                let jitter = rng.range(-0.2 * hw, 0.2 * hw);
                let px = b.center_xz[0] + jitter;
                let pz = b.center_xz[1] + sign * (hd + 1.1);
                if !point_in_buildings(px, pz, buildings, 0.3) {
                    push(
                        &mut props,
                        &mut rng,
                        Vec3::new(px, 0.0, pz),
                        if sign > 0.0 { 0.0 } else { PI },
                        PropSlotKind::ShopThreshold,
                    );
                }
            }
        }

        props
    }

    fn generate_signs_near(
        &self,
        cell: CellCoord,
        district: &DistrictDef,
        layout: &LocalLayout,
        buildings: &[ParcelBuilding],
    ) -> Vec<SignSlot> {
        let mut signs: Vec<SignSlot> = Vec::new();
        let mut rng = Rng::new(cell_rng_seed(self.seed, cell, 0x5167));
        let density = district.sign_density.clamp(0.1, 1.5);
        let mut push = |signs: &mut Vec<SignSlot>,
                        rng: &mut Rng,
                        pos: Vec3,
                        yaw: f32,
                        size_m: [f32; 2],
                        kind: SignSlotKind,
                        accent_rgb: [f32; 3],
                        label_hint: String| {
            if !pos.is_finite() || !size_m[0].is_finite() || !size_m[1].is_finite() {
                return;
            }
            let did = self.district_id_at(pos.x, pos.z).unwrap_or(district.id);
            signs.push(SignSlot {
                pos,
                yaw: if yaw.is_finite() { yaw } else { 0.0 },
                size_m: [size_m[0].max(0.2), size_m[1].max(0.2)],
                kind,
                district: did,
                accent_rgb: sanitize_rgb(accent_rgb),
                label_hint,
                seed: rng.next_u32(),
            });
        };

        for b in buildings {
            let sign_pos = if b.center_xz[1] < layout.center_z { 1.0 } else { -1.0 };
            let (hw, hd) = building_world_half_extents(b);
            let face_z = b.center_xz[1] + sign_pos * (hd + 0.14);
            let face_yaw = if sign_pos > 0.0 { 0.0 } else { PI };
            let cx = b.center_xz[0];
            let cz = b.center_xz[1];
            let accent = pick_accent(&district.accent_colors, &mut rng);
            let word = sign_word(&mut rng, &district.name);
            let district_label = district.name.to_uppercase();

            if rng.chance((0.55 * density).clamp(0.08, 0.95)) {
                push(
                    &mut signs,
                    &mut rng,
                    Vec3::new(cx, 3.4, face_z),
                    face_yaw,
                    [(hw * 0.7).clamp(2.5, 7.5), 1.2],
                    SignSlotKind::FasciaBoard,
                    accent,
                    word.clone(),
                );
            }
            if rng.chance((0.35 * density).clamp(0.06, 0.85)) {
                let side = if rng.chance(0.5) { 1.0 } else { -1.0 };
                let off = hw * 0.72 * side;
                let blade_y = rng.range(4.5, 8.5);
                push(
                    &mut signs,
                    &mut rng,
                    Vec3::new(cx + off, blade_y, face_z + sign_pos * 0.22),
                    face_yaw + FRAC_PI_2,
                    [0.9, 3.2],
                    SignSlotKind::BladeNeon,
                    accent,
                    word.clone(),
                );
            }
            if rng.chance((0.40 * density).clamp(0.08, 0.9)) {
                let off = rng.range(-0.35 * hw, 0.35 * hw);
                push(
                    &mut signs,
                    &mut rng,
                    Vec3::new(cx + off, 1.9, face_z + sign_pos * 0.03),
                    face_yaw,
                    [1.4, 2.0],
                    SignSlotKind::EyeLevelPoster,
                    accent,
                    word.clone(),
                );
            }
            if rng.chance((0.28 * density).clamp(0.05, 0.8)) {
                push(
                    &mut signs,
                    &mut rng,
                    Vec3::new(cx, 2.8, face_z + sign_pos * 0.02),
                    face_yaw,
                    [2.4, 1.6],
                    SignSlotKind::WallStencil,
                    accent,
                    district_label.clone(),
                );
            }
            if b.height_m >= 30.0 && rng.chance((0.35 * density).clamp(0.05, 0.8)) {
                let mono_h = rng.range(3.0, 6.5);
                // Anchor the rooftop monolith frame flush to the real roof plane of this massing
                // (never floating in mid-air above a lower core or wing roof).
                let roof_y = roof_anchor_height(b);
                push(
                    &mut signs,
                    &mut rng,
                    Vec3::new(cx, roof_y + mono_h * 0.5 + 0.16, cz),
                    0.0,
                    [(hw * 0.8).clamp(3.5, 11.0), mono_h],
                    SignSlotKind::RooftopMonolith,
                    accent,
                    district_label.clone(),
                );
            }
        }

        // Highway / arterial exit gantries with real upcoming district names and distances.
        for (idx, highway) in self.highways.iter().enumerate() {
            if !highway.tier.is_major() {
                continue;
            }
            let samples = &self.caches.road_samples[idx];
            let inside: Vec<usize> = samples
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    s.pos.x >= layout.min_x
                        && s.pos.x <= layout.max_x
                        && s.pos.z >= layout.min_z
                        && s.pos.z <= layout.max_z
                })
                .map(|(i, _)| i)
                .collect();
            if inside.is_empty() {
                continue;
            }
            if !rng.chance((0.12 * density).clamp(0.03, 0.28)) {
                continue;
            }
            let start = rng.index(inside.len());
            let tries = inside.len().min(8);
            for attempt in 0..tries {
                let sample_idx = inside[(start + attempt * inside.len() / tries.max(1)) % inside.len()];
                let s = &samples[sample_idx];
                if let Some(label) = self.upcoming_district_label(highway, samples, sample_idx) {
                    let accent = pick_accent(&district.accent_colors, &mut rng);
                    push(
                        &mut signs,
                        &mut rng,
                        Vec3::new(s.pos.x, s.pos.y + 6.2, s.pos.z),
                        atan2_yaw(-s.tangent.x, -s.tangent.z),
                        [(s.width_m * 0.55).clamp(5.0, 14.0), 1.8],
                        SignSlotKind::HighwayExitGantry,
                        accent,
                        label,
                    );
                    break;
                }
            }
        }

        signs
    }

    fn upcoming_district_label(
        &self,
        spline: &HighwaySpline,
        samples: &[SplineSample],
        sample_idx: usize,
    ) -> Option<String> {
        if samples.is_empty() || sample_idx >= samples.len() {
            return None;
        }
        let start = samples[sample_idx].pos;
        let current_id = self.district_id_at(start.x, start.z);
        let max_steps = if spline.closed_loop {
            samples.len()
        } else {
            samples.len().saturating_sub(sample_idx + 1)
        };
        let mut dist = 0.0f32;
        let mut prev = start;
        for step in 1..=max_steps {
            let idx = sample_idx + step;
            let s = if spline.closed_loop {
                &samples[idx % samples.len()]
            } else if idx < samples.len() {
                &samples[idx]
            } else {
                break;
            };
            let dx = s.pos.x - prev.x;
            let dz = s.pos.z - prev.z;
            dist += (dx * dx + dz * dz).sqrt();
            prev = s.pos;
            if let Some(id) = self.district_id_at(s.pos.x, s.pos.z) {
                if current_id.map_or(true, |c| c != id) && dist >= 120.0 {
                    let name = self
                        .district_by_id(id)
                        .map(|d| d.name.to_uppercase())
                        .unwrap_or_else(|| format!("DISTRICT {}", id.0));
                    return Some(format!("{} {:.1} KM", name, dist / 1000.0));
                }
            }
            if dist > 2800.0 {
                break;
            }
        }
        None
    }
}

fn build_caches(
    size_m: f32,
    cell_size_m: f32,
    origin_xz: [f32; 2],
    highways: &[HighwaySpline],
    streets: &[HighwaySpline],
    rails: &[RailSpline],
    waterways: &[WaterwaySpline],
) -> Caches {
    let mut caches = Caches::default();
    for highway in highways {
        let samples = highway.sample_uniform(SAMPLE_STEP_M);
        for w in samples.windows(2) {
            let width = 0.5 * (w[0].width_m + w[1].width_m);
            caches.exclusion_roads.push(ExclusionSeg {
                a: Vec2::new(w[0].pos.x, w[0].pos.z),
                b: Vec2::new(w[1].pos.x, w[1].pos.z),
                half_width: width * 0.5 + ROAD_BUILDING_CLEARANCE,
                circle: true,
            });
        }
        let pillars = pillars_from_samples(&samples, 28.0);
        caches.road_samples.push(samples);
        caches.road_pillars.push(pillars);
    }
    let nx = (size_m / cell_size_m).ceil().max(1.0) as i32;
    let nz = nx;
    for street in streets {
        let mut samples = street.sample_uniform(SAMPLE_STEP_M);
        if street.closed_loop && samples.len() >= 2 {
            let first = samples[0];
            samples.push(first);
        }
        for w in samples.windows(2) {
            let width = 0.5 * (w[0].width_m + w[1].width_m);
            caches.exclusion_roads.push(ExclusionSeg {
                a: Vec2::new(w[0].pos.x, w[0].pos.z),
                b: Vec2::new(w[1].pos.x, w[1].pos.z),
                half_width: width * 0.5 + ROAD_BUILDING_CLEARANCE,
                circle: false,
            });
        }
        let pillars = pillars_from_samples(&samples, 28.0);
        if !samples.is_empty() {
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_z = f32::INFINITY;
            let mut max_z = f32::NEG_INFINITY;
            for s in &samples {
                min_x = min_x.min(s.pos.x);
                max_x = max_x.max(s.pos.x);
                min_z = min_z.min(s.pos.z);
                max_z = max_z.max(s.pos.z);
            }
            let cx0 = ((min_x - origin_xz[0]) / cell_size_m).floor() as i32 - 1;
            let cx1 = ((max_x - origin_xz[0]) / cell_size_m).floor() as i32 + 1;
            let cz0 = ((min_z - origin_xz[1]) / cell_size_m).floor() as i32 - 1;
            let cz1 = ((max_z - origin_xz[1]) / cell_size_m).floor() as i32 + 1;
            for cz in cz0.max(0)..=cz1.min(nz - 1) {
                for cx in cx0.max(0)..=cx1.min(nx - 1) {
                    let cmin = [
                        origin_xz[0] + cx as f32 * cell_size_m,
                        origin_xz[1] + cz as f32 * cell_size_m,
                    ];
                    let cmax = [cmin[0] + cell_size_m, cmin[1] + cell_size_m];
                    let mut tmp = Vec::new();
                    append_chunks(
                        &mut tmp,
                        street.id,
                        &street.name,
                        street.tier,
                        street.lanes_per_dir,
                        false,
                        &samples,
                        &pillars,
                        cmin,
                        cmax,
                    );
                    if !tmp.is_empty() {
                        caches
                            .street_chunks
                            .entry(CellCoord::new(cx, cz))
                            .or_default()
                            .extend(tmp);
                    }
                }
            }
        }
        caches.street_samples.push(samples);
    }
    for rail in rails {
        let samples = rail.sample_uniform(SAMPLE_STEP_M);
        for w in samples.windows(2) {
            caches.exclusion_rails.push(ExclusionSeg {
                a: Vec2::new(w[0].pos.x, w[0].pos.z),
                b: Vec2::new(w[1].pos.x, w[1].pos.z),
                half_width: 1.8 + RAIL_BUILDING_CLEARANCE,
                circle: true,
            });
        }
        let pillars = pillars_from_samples(&samples, 26.0);
        caches.rail_samples.push(samples);
        caches.rail_pillars.push(pillars);
    }
    for waterway in waterways {
        let samples = waterway.sample_uniform(SAMPLE_STEP_M);
        for w in samples.windows(2) {
            let width = 0.5 * (w[0].width_m + w[1].width_m);
            let a = Vec2::new(w[0].pos.x, w[0].pos.z);
            let b = Vec2::new(w[1].pos.x, w[1].pos.z);
            caches.exclusion_water.push(ExclusionSeg {
                a,
                b,
                half_width: width * 0.5 + WATER_BUILDING_CLEARANCE,
                circle: true,
            });
            caches.water_segs.push(WaterCacheSeg { a, b, width });
        }
        caches.water_samples.push(samples);
    }
    for waterway in waterways {
        for c in waterway.detect_crossings(highways, rails) {
            caches.bridges.push(c);
        }
    }
    caches.bridges.sort_by(|a, b| {
        a.pos
            .x
            .total_cmp(&b.pos.x)
            .then_with(|| a.pos.z.total_cmp(&b.pos.z))
            .then_with(|| bridge_kind_rank(a.kind).cmp(&bridge_kind_rank(b.kind)))
    });
    for seg in caches
        .exclusion_roads
        .iter()
        .chain(caches.exclusion_rails.iter())
        .chain(caches.exclusion_water.iter())
    {
        insert_exclusion_grid(&mut caches.exclusion_grid, *seg);
    }
    caches
}

fn insert_exclusion_grid(
    grid: &mut BTreeMap<(i32, i32), Vec<ExclusionSeg>>,
    seg: ExclusionSeg,
) {
    let pad = seg.half_width + EXCLUSION_RADIUS_PAD;
    let x0 = seg.a.x.min(seg.b.x) - pad;
    let x1 = seg.a.x.max(seg.b.x) + pad;
    let z0 = seg.a.y.min(seg.b.y) - pad;
    let z1 = seg.a.y.max(seg.b.y) + pad;
    let ix0 = (x0 / EXCLUSION_BUCKET_M).floor() as i32;
    let ix1 = (x1 / EXCLUSION_BUCKET_M).floor() as i32;
    let iz0 = (z0 / EXCLUSION_BUCKET_M).floor() as i32;
    let iz1 = (z1 / EXCLUSION_BUCKET_M).floor() as i32;
    if (ix1 - ix0).abs() > 256 || (iz1 - iz0).abs() > 256 {
        return;
    }
    for iz in iz0..=iz1 {
        for ix in ix0..=ix1 {
            grid.entry((ix, iz)).or_default().push(seg);
        }
    }
}

fn add_local_street_chunks(
    out: &mut Vec<RoadChunk>,
    cell: CellCoord,
    layout: &LocalLayout,
) {
    let horizontal_id = 0x0200_0000u32
        | ((cell.x as u32 & 0x3ff) << 13)
        | ((cell.z as u32 & 0x3ff) << 3);
    let vertical_id = horizontal_id | 1;
    let horizontal_pts: Vec<Vec3> = (0..=4)
        .map(|k| {
            let f = k as f32 / 4.0;
            Vec3::new(
                lerp(layout.min_x, layout.max_x, f),
                0.0,
                layout.center_z,
            )
        })
        .collect();
    out.push(RoadChunk {
        spline_id: horizontal_id,
        name: format!("Local Street {},{}", cell.x, cell.z),
        tier: RoadTier::LocalStreet,
        lanes_per_dir: 1,
        deck_width_m: layout.corridor_h_w,
        centerline: horizontal_pts,
        pillar_positions: Vec::new(),
        is_bridge: false,
        is_tunnel: false,
        is_rail: false,
        speed_limit_kmh: 30.0,
    });
    let vertical_pts: Vec<Vec3> = (0..=4)
        .map(|k| {
            let f = k as f32 / 4.0;
            Vec3::new(
                layout.center_x,
                0.0,
                lerp(layout.min_z, layout.max_z, f),
            )
        })
        .collect();
    let (tier, speed) = if layout.vertical_alley {
        (RoadTier::ServiceAlley, 15.0)
    } else {
        (RoadTier::LocalStreet, 25.0)
    };
    out.push(RoadChunk {
        spline_id: vertical_id,
        name: format!("Alley {},{}", cell.x, cell.z),
        tier,
        lanes_per_dir: 1,
        deck_width_m: layout.corridor_v_w,
        centerline: vertical_pts,
        pillar_positions: Vec::new(),
        is_bridge: false,
        is_tunnel: false,
        is_rail: false,
        speed_limit_kmh: speed,
    });
}

#[allow(clippy::too_many_arguments)]
fn append_chunks(
    out: &mut Vec<RoadChunk>,
    spline_id: u32,
    name: &str,
    tier: RoadTier,
    lanes_per_dir: u8,
    is_rail: bool,
    samples: &[SplineSample],
    pillars: &[Vec3],
    min: [f32; 2],
    max: [f32; 2],
) {
    let mut run: Vec<SplineSample> = Vec::new();
    let flush = |run: &mut Vec<SplineSample>, out: &mut Vec<RoadChunk>| {
        if run.len() >= 2 {
            let mut width_sum = 0.0f32;
            let mut speed_sum = 0.0f32;
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_z = f32::INFINITY;
            let mut max_z = f32::NEG_INFINITY;
            let mut is_bridge = false;
            let mut is_tunnel = false;
            let centerline: Vec<Vec3> = run
                .iter()
                .map(|s| {
                    width_sum += s.width_m;
                    speed_sum += s.speed_limit_kmh;
                    min_x = min_x.min(s.pos.x);
                    max_x = max_x.max(s.pos.x);
                    min_z = min_z.min(s.pos.z);
                    max_z = max_z.max(s.pos.z);
                    is_bridge |= s.is_bridge;
                    is_tunnel |= s.is_tunnel;
                    s.pos
                })
                .collect();
            let n = run.len() as f32;
            let chunk_pillars: Vec<Vec3> = pillars
                .iter()
                .copied()
                .filter(|p| {
                    p.x >= min_x - 4.0
                        && p.x <= max_x + 4.0
                        && p.z >= min_z - 4.0
                        && p.z <= max_z + 4.0
                })
                .collect();
            out.push(RoadChunk {
                spline_id,
                name: name.to_string(),
                tier,
                lanes_per_dir,
                deck_width_m: (width_sum / n).max(1.0),
                centerline,
                pillar_positions: chunk_pillars,
                is_bridge,
                is_tunnel,
                is_rail,
                speed_limit_kmh: (speed_sum / n).max(5.0),
            });
        }
        run.clear();
    };
    for &s in samples {
        let inside = s.pos.x >= min[0]
            && s.pos.x <= max[0]
            && s.pos.z >= min[1]
            && s.pos.z <= max[1];
        if inside {
            run.push(s);
        } else {
            flush(&mut run, out);
        }
    }
    flush(&mut run, out);
}

fn fallback_district(id: DistrictId) -> DistrictDef {
    DistrictDef {
        id,
        kind: DistrictKind::Custom(0),
        name: format!("District {}", id.0),
        polygon_xz: Vec::new(),
        min_height_m: 12.0,
        max_height_m: 48.0,
        parcel_width_range: [16.0, 32.0],
        parcel_depth_range: [14.0, 28.0],
        weathering_range: [0.1, 0.6],
        prop_density: 0.4,
        sign_density: 0.4,
        day_traffic_weight: 1.0,
        massing_weights: vec![(MassingArchetype::CourtyardMidrise, 1.0)],
        material_palette: vec!["concrete_gritty".into()],
        accent_colors: vec![[1.0, 0.75, 0.35]],
    }
}

fn podium_options(m: MassingArchetype) -> &'static [PodiumStyle] {
    match m {
        MassingArchetype::SteppedSupertall => &[
            PodiumStyle::PlinthGarage,
            PodiumStyle::GrandColonnade,
            PodiumStyle::ElevatedConcourse,
        ],
        MassingArchetype::TwinSkybridge => &[
            PodiumStyle::GrandColonnade,
            PodiumStyle::PlinthGarage,
            PodiumStyle::ElevatedConcourse,
        ],
        MassingArchetype::CantileveredMegablock => &[
            PodiumStyle::RecessedShopfront,
            PodiumStyle::ElevatedConcourse,
            PodiumStyle::PlinthGarage,
        ],
        MassingArchetype::SlopedBladeTower => &[
            PodiumStyle::GrandColonnade,
            PodiumStyle::RecessedShopfront,
            PodiumStyle::PlinthGarage,
        ],
        MassingArchetype::CourtyardMidrise => &[
            PodiumStyle::RecessedShopfront,
            PodiumStyle::GrandColonnade,
            PodiumStyle::PlinthGarage,
        ],
        MassingArchetype::AlleyShopfront => &[
            PodiumStyle::RecessedShopfront,
            PodiumStyle::CorrugatedShutterBay,
        ],
        MassingArchetype::SawtoothWarehouse => &[
            PodiumStyle::CorrugatedShutterBay,
            PodiumStyle::LoadingDock,
        ],
        MassingArchetype::CivicRotunda => &[
            PodiumStyle::GrandColonnade,
            PodiumStyle::ElevatedConcourse,
            PodiumStyle::RecessedShopfront,
        ],
    }
}

fn shaft_options(m: MassingArchetype) -> &'static [ShaftStyle] {
    match m {
        MassingArchetype::SteppedSupertall => &[
            ShaftStyle::CurtainGlassGrid,
            ShaftStyle::TwinFinTower,
            ShaftStyle::BrutalistRibs,
        ],
        MassingArchetype::TwinSkybridge => &[
            ShaftStyle::CurtainGlassGrid,
            ShaftStyle::TwinFinTower,
        ],
        MassingArchetype::CantileveredMegablock => &[
            ShaftStyle::HabPodCantilever,
            ShaftStyle::CurtainGlassGrid,
            ShaftStyle::TwinFinTower,
        ],
        MassingArchetype::SlopedBladeTower => &[
            ShaftStyle::CurtainGlassGrid,
            ShaftStyle::BrutalistRibs,
            ShaftStyle::TwinFinTower,
        ],
        MassingArchetype::CourtyardMidrise => &[
            ShaftStyle::BrickRecessedWindows,
            ShaftStyle::BrutalistRibs,
            ShaftStyle::HabPodCantilever,
        ],
        MassingArchetype::AlleyShopfront => &[
            ShaftStyle::BrickRecessedWindows,
            ShaftStyle::HabPodCantilever,
            ShaftStyle::BrutalistRibs,
        ],
        MassingArchetype::SawtoothWarehouse => &[
            ShaftStyle::IndustrialCladding,
            ShaftStyle::BrutalistRibs,
        ],
        MassingArchetype::CivicRotunda => &[
            ShaftStyle::BrutalistRibs,
            ShaftStyle::BrickRecessedWindows,
            ShaftStyle::CurtainGlassGrid,
        ],
    }
}

fn crown_options(m: MassingArchetype) -> &'static [CrownStyle] {
    match m {
        MassingArchetype::SteppedSupertall => &[
            CrownStyle::AntennaSpire,
            CrownStyle::SlopedGlassCrown,
            CrownStyle::HelipadDeck,
        ],
        MassingArchetype::TwinSkybridge => &[
            CrownStyle::HelipadDeck,
            CrownStyle::AntennaSpire,
            CrownStyle::MechanicalPenthouse,
        ],
        MassingArchetype::CantileveredMegablock => &[
            CrownStyle::BillboardFrame,
            CrownStyle::HelipadDeck,
            CrownStyle::MechanicalPenthouse,
        ],
        MassingArchetype::SlopedBladeTower => &[
            CrownStyle::SlopedGlassCrown,
            CrownStyle::AntennaSpire,
            CrownStyle::BillboardFrame,
        ],
        MassingArchetype::CourtyardMidrise => &[
            CrownStyle::MechanicalPenthouse,
            CrownStyle::CoolingTowers,
            CrownStyle::BillboardFrame,
        ],
        MassingArchetype::AlleyShopfront => &[
            CrownStyle::MechanicalPenthouse,
            CrownStyle::BillboardFrame,
        ],
        MassingArchetype::SawtoothWarehouse => &[
            CrownStyle::CoolingTowers,
            CrownStyle::MechanicalPenthouse,
        ],
        MassingArchetype::CivicRotunda => &[
            CrownStyle::MechanicalPenthouse,
            CrownStyle::SlopedGlassCrown,
            CrownStyle::AntennaSpire,
        ],
    }
}

fn roof_anchor_height(b: &ParcelBuilding) -> f32 {
    let h = b.height_m.max(6.0);
    let ph_std = (h * 0.15).clamp(4.4, 10.5).min(h * 0.36);
    match b.massing {
        MassingArchetype::AlleyShopfront => {
            let ph = (h * 0.30).clamp(4.2, 5.4).min(h * 0.45);
            let rem = (h - ph).max(2.5);
            ph + (rem * 0.94).max(2.5)
        }
        MassingArchetype::CantileveredMegablock => {
            ph_std + (h - ph_std).max(5.0) * 0.78
        }
        MassingArchetype::CourtyardMidrise => {
            ph_std + (h - ph_std).max(5.0) * 0.88
        }
        MassingArchetype::SawtoothWarehouse => {
            let base_y = 0.30f32;
            let ph = (h * 0.22).clamp(3.4, 5.0).min(h * 0.35);
            base_y + (h - base_y - ph).max(4.0)
        }
        _ => h,
    }
}

fn occupancy_probability(kind: DistrictKind) -> f32 {
    // Every urban parcel block is developed (or shrunk to fit exclusions), so elevated highway
    // and street canyon views never reveal accidental bare slab voids.
    match kind {
        DistrictKind::CorpCore => 1.0,
        DistrictKind::NeonMarket => 1.0,
        DistrictKind::TransitPlaza => 1.0,
        DistrictKind::HarborCanal => 1.0,
        DistrictKind::Megadocks => 1.0,
        DistrictKind::TheStacks => 1.0,
        DistrictKind::CliffSkyway => 1.0,
        DistrictKind::Custom(_) => 0.92,
    }
}

fn kind_tag(kind: DistrictKind) -> u64 {
    match kind {
        DistrictKind::CorpCore => 1,
        DistrictKind::NeonMarket => 2,
        DistrictKind::TransitPlaza => 3,
        DistrictKind::HarborCanal => 4,
        DistrictKind::Megadocks => 5,
        DistrictKind::TheStacks => 6,
        DistrictKind::CliffSkyway => 7,
        DistrictKind::Custom(v) => 100 + v as u64,
    }
}

fn weighted_massing(weights: &[(MassingArchetype, f32)], rng: &mut Rng) -> MassingArchetype {
    let mut total = 0.0f32;
    for &(_, w) in weights {
        if w.is_finite() && w > 0.0 {
            total += w;
        }
    }
    if total <= 0.0 {
        return weights
            .first()
            .map(|x| x.0)
            .unwrap_or(MassingArchetype::CourtyardMidrise);
    }
    let mut roll = rng.f32() * total;
    for &(m, w) in weights {
        if w.is_finite() && w > 0.0 {
            roll -= w;
            if roll <= 0.0 {
                return m;
            }
        }
    }
    weights
        .last()
        .map(|x| x.0)
        .unwrap_or(MassingArchetype::CourtyardMidrise)
}

fn choose_static<T: Copy>(list: &'static [T], rng: &mut Rng) -> Option<T> {
    if list.is_empty() {
        None
    } else {
        Some(list[rng.index(list.len())])
    }
}

fn tint_from_palette(accents: &[[f32; 3]], rng: &mut Rng) -> [f32; 3] {
    if accents.is_empty() {
        let v = rng.range(0.78, 1.05);
        return [v, v * 0.99, v * 0.97];
    }
    let c = accents[rng.index(accents.len())];
    let c = sanitize_rgb(c);
    let lum = ((c[0] + c[1] + c[2]) / 3.0).clamp(0.0, 1.0);
    let mix = rng.range(0.16, 0.38);
    let base = 0.86 + rng.range(-0.04, 0.08);
    [
        (base * (1.0 - mix) + (c[0].max(lum) * 0.85 + 0.15) * mix).clamp(0.05, 1.2),
        (base * (1.0 - mix) + (c[1].max(lum) * 0.85 + 0.15) * mix).clamp(0.05, 1.2),
        (base * (1.0 - mix) + (c[2].max(lum) * 0.85 + 0.15) * mix).clamp(0.05, 1.2),
    ]
}

fn pick_accent(accents: &[[f32; 3]], rng: &mut Rng) -> [f32; 3] {
    if accents.is_empty() {
        return [1.0, 0.75, 0.35];
    }
    sanitize_rgb(accents[rng.index(accents.len())])
}

fn sanitize_rgb(c: [f32; 3]) -> [f32; 3] {
    [
        if c[0].is_finite() { c[0].clamp(0.0, 4.0) } else { 0.0 },
        if c[1].is_finite() { c[1].clamp(0.0, 4.0) } else { 0.0 },
        if c[2].is_finite() { c[2].clamp(0.0, 4.0) } else { 0.0 },
    ]
}

fn sign_word(rng: &mut Rng, district: &str) -> String {
    const WORDS: [&str; 12] = [
        "OPEN", "24H", "NOODLES", "ARCADE", "MARKET", "CAFE", "HOTEL", "TRANSIT", "DOCKS",
        "DATA", "LEVEL 2", "GARAGE",
    ];
    let w = WORDS[rng.index(WORDS.len())];
    if rng.chance(0.45) {
        format!("{} {}", w, district.to_uppercase())
    } else {
        w.to_string()
    }
}

fn make_building_id(seed: u64, cell: CellCoord, idx: usize) -> u64 {
    let h = splitmix64(seed ^ 0x9E37_79B9_7F4A_7C15);
    let sx = (cell.x as u64) & 0x1F_FFFF;
    let sz = (cell.z as u64) & 0x1F_FFFF;
    ((h >> 44) << 44) | (sx << 23) | (sz << 2) | (idx as u64 & 0x3)
}

fn cell_rng_seed(seed: u64, cell: CellCoord, salt: u64) -> u64 {
    splitmix64(
        seed ^ ((cell.x as u32 as u64) << 32) ^ (cell.z as u32 as u64) ^ salt.wrapping_mul(0x9E37_79B9),
    )
}

fn building_world_half_extents(b: &ParcelBuilding) -> (f32, f32) {
    let (s, c) = b.yaw.sin_cos();
    let sx = b.size_xz[0].max(0.5);
    let sz = b.size_xz[1].max(0.5);
    (
        0.5 * (c.abs() * sx + s.abs() * sz),
        0.5 * (s.abs() * sx + c.abs() * sz),
    )
}

fn point_in_buildings(x: f32, z: f32, buildings: &[ParcelBuilding], margin: f32) -> bool {
    for b in buildings {
        let (hx, hz) = building_world_half_extents(b);
        let dx = (x - b.center_xz[0]).abs();
        let dz = (z - b.center_xz[1]).abs();
        if dx <= hx + margin && dz <= hz + margin {
            return true;
        }
    }
    false
}

fn sanitize_height_min(v: f32) -> f32 {
    if v.is_finite() && v >= 4.0 {
        v
    } else {
        12.0
    }
}

fn sanitize_height_max(v: f32, min_h: f32) -> f32 {
    if v.is_finite() && v >= min_h {
        v
    } else {
        min_h + 24.0
    }
}

fn sanitize_pair(p: [f32; 2], dlo: f32, dhi: f32) -> [f32; 2] {
    let lo = if p[0].is_finite() && p[0] >= 0.0 {
        p[0].max(1.0)
    } else {
        dlo
    };
    let hi = if p[1].is_finite() && p[1] >= lo {
        p[1]
    } else {
        lo.max(dhi)
    };
    [lo, hi]
}

fn atan2_yaw(dx: f32, dz: f32) -> f32 {
    if dx.is_finite() && dz.is_finite() {
        dx.atan2(dz)
    } else {
        0.0
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if (b - a).abs() < 1.0e-6 {
        return if x >= b { 1.0 } else { 0.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn periodic_bump(h: f32, center: f32, half_width: f32) -> f32 {
    if !h.is_finite() || !center.is_finite() || !(half_width > 0.0) {
        return 0.0;
    }
    let d = (h - center).rem_euclid(24.0);
    let d = d.min(24.0 - d);
    if d >= half_width {
        0.0
    } else {
        0.5 * (1.0 + (PI * d / half_width).cos())
    }
}

fn normalize_xz(v: Vec2) -> Vec2 {
    let l = v.length();
    if l.is_finite() && l > 1.0e-6 {
        v / l
    } else {
        Vec2::X
    }
}

fn segment_intersection_2d(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Option<(Vec2, f32, f32)> {
    let r = b - a;
    let s = d - c;
    let denom = r.x * s.y - r.y * s.x;
    if denom.abs() < 1.0e-6 {
        return None;
    }
    let ac = c - a;
    let t = (ac.x * s.y - ac.y * s.x) / denom;
    let u = (ac.x * r.y - ac.y * r.x) / denom;
    if (-1.0e-4..=1.0 + 1.0e-4).contains(&t) && (-1.0e-4..=1.0 + 1.0e-4).contains(&u) {
        let t = t.clamp(0.0, 1.0);
        let u = u.clamp(0.0, 1.0);
        Some((a + r * t, t, u))
    } else {
        None
    }
}

fn clip_aabb_axis(p: f32, d: f32, min: f32, max: f32, t0: &mut f32, t1: &mut f32) -> bool {
    if d.abs() < 1.0e-8 {
        return p >= min && p <= max;
    }
    let mut ta = (min - p) / d;
    let mut tb = (max - p) / d;
    if ta > tb {
        std::mem::swap(&mut ta, &mut tb);
    }
    *t0 = t0.max(ta);
    *t1 = t1.min(tb);
    *t0 <= *t1
}

/// Whether capsule of radius `pad` around segment `a..b` intersects the oriented box centred at
/// `(cx, cz)` with local half extents `(hx, hz)` rotated by `yaw`.
fn segment_hits_oriented_box(a: Vec2, b: Vec2, cx: f32, cz: f32, hx: f32, hz: f32, yaw: f32, pad: f32) -> bool {
    let (s, c) = yaw.sin_cos();
    let to_local = |p: Vec2| -> Vec2 {
        let dx = p.x - cx;
        let dz = p.y - cz;
        Vec2::new(dx * c - dz * s, dx * s + dz * c)
    };
    let la = to_local(a);
    let lb = to_local(b);
    let lx = hx + pad;
    let lz = hz + pad;
    if la.x.max(lb.x) < -lx
        || la.x.min(lb.x) > lx
        || la.y.max(lb.y) < -lz
        || la.y.min(lb.y) > lz
    {
        return false;
    }
    let d = lb - la;
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    if !clip_aabb_axis(la.x, d.x, -lx, lx, &mut t0, &mut t1) {
        return false;
    }
    clip_aabb_axis(la.y, d.y, -lz, lz, &mut t0, &mut t1)
}

fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= 1.0e-10 {
        return (p - a).length();
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    let q = a + ab * t;
    (p - q).length()
}

fn point_in_polygon(x: f32, z: f32, poly: &[[f32; 2]]) -> bool {
    if poly.len() < 3 || !x.is_finite() || !z.is_finite() {
        return false;
    }
    // Boundary inclusive check first.
    let p = Vec2::new(x, z);
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        if !a[0].is_finite() || !a[1].is_finite() || !b[0].is_finite() || !b[1].is_finite() {
            continue;
        }
        if point_segment_distance(p, Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1])) <= 1.0e-4 {
            return true;
        }
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = poly[i][0];
        let zi = poly[i][1];
        let xj = poly[j][0];
        let zj = poly[j][1];
        if !xi.is_finite() || !zi.is_finite() || !xj.is_finite() || !zj.is_finite() {
            j = i;
            continue;
        }
        let crosses = (zi > z) != (zj > z);
        if crosses {
            let x_at = (xj - xi) * (z - zi) / (zj - zi) + xi;
            if x < x_at {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn sanitize_t(t: f32, closed: bool) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    if closed {
        t.rem_euclid(1.0)
    } else {
        t.clamp(0.0, 1.0)
    }
}

fn segment_indices(n: usize, closed: bool, t: f32) -> (usize, usize, f32) {
    if n < 2 {
        return (0, 0, 0.0);
    }
    if closed {
        let s = t * n as f32;
        let floor = s.floor();
        let i = (floor as isize).rem_euclid(n as isize) as usize;
        let u = (s - floor).clamp(0.0, 1.0);
        (i, (i + 1) % n, u)
    } else {
        let s = t * (n - 1) as f32;
        let floor = s.floor();
        let i = (floor as isize).clamp(0, (n - 2) as isize) as usize;
        // At t = 1 `floor` is n - 1 and clamped `i` is n - 2, so derive u from the clamped
        // segment index to land exactly on the last waypoint (ramps reach the ground target).
        let u = (s - i as f32).clamp(0.0, 1.0);
        (i, i + 1, u)
    }
}

fn spline_eval(pts: &[Vec3], closed: bool, t: f32) -> (Vec3, Vec3) {
    let n = pts.len();
    if n == 0 {
        return (Vec3::ZERO, Vec3::NEG_Z);
    }
    if n == 1 {
        return (pts[0], Vec3::NEG_Z);
    }
    let t = sanitize_t(t, closed);
    let (i, j, u) = segment_indices(n, closed, t);
    let idx = |k: isize| -> Vec3 {
        if closed {
            pts[k.rem_euclid(n as isize) as usize]
        } else {
            pts[k.clamp(0, (n - 1) as isize) as usize]
        }
    };
    let p0 = idx(i as isize - 1);
    let p1 = idx(i as isize);
    let p2 = idx(j as isize);
    let p3 = idx(j as isize + 1);
    let u2 = u * u;
    let u3 = u2 * u;
    let pos = 0.5
        * ((2.0 * p1)
            + (-p0 + p2) * u
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u3);
    let d = 0.5
        * ((-p0 + p2)
            + 2.0 * (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u
            + 3.0 * (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u2);
    let tangent = if d.length_squared() > 1.0e-10 {
        d.normalize()
    } else {
        let fallback = p2 - p1;
        if fallback.length_squared() > 1.0e-10 {
            fallback.normalize()
        } else {
            Vec3::NEG_Z
        }
    };
    (pos, tangent)
}

fn spline_curvature(pts: &[Vec3], closed: bool, t: f32) -> f32 {
    if pts.len() < 2 {
        return 0.0;
    }
    let eps = 1.0e-3f32;
    let ta = if closed {
        t - eps
    } else {
        (t - eps).max(0.0)
    };
    let tb = if closed {
        t + eps
    } else {
        (t + eps).min(1.0)
    };
    let (pa, tan_a) = spline_eval(pts, closed, ta);
    let (pb, tan_b) = spline_eval(pts, closed, tb);
    let ds = (pb - pa).length();
    if !ds.is_finite() || ds <= 1.0e-6 {
        return 0.0;
    }
    let ang = tan_a.dot(tan_b).clamp(-1.0, 1.0).acos();
    if ang.is_finite() {
        (ang / ds).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

fn right_from_tangent(tangent: Vec3) -> Vec3 {
    let r = tangent.cross(Vec3::Y);
    if r.length_squared() > 1.0e-10 {
        r.normalize()
    } else {
        Vec3::X
    }
}

fn spline_uniform_params(pts: &[Vec3], closed: bool, step_m: f32) -> Vec<f32> {
    let n = pts.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![0.0];
    }
    let step = if step_m.is_finite() && step_m > 0.0 {
        step_m.clamp(0.25, 500.0)
    } else {
        8.0
    };
    let dense = ((n as f32 * 20.0).ceil() as usize).clamp(64, 8192);
    let mut ts = Vec::with_capacity(dense + 1);
    let mut lens = Vec::with_capacity(dense + 1);
    let mut prev = spline_eval(pts, closed, 0.0).0;
    ts.push(0.0);
    lens.push(0.0);
    let mut total = 0.0f32;
    for i in 1..=dense {
        let t = i as f32 / dense as f32;
        let pos = spline_eval(pts, closed, t).0;
        let d = (pos - prev).length();
        if d.is_finite() {
            total += d;
        }
        ts.push(t);
        lens.push(total);
        prev = pos;
    }
    if !total.is_finite() || total <= 1.0e-4 {
        return vec![0.0];
    }
    let count = ((total / step).ceil().max(1.0) as usize).min(100_000);
    let samples = if closed { count } else { count + 1 };
    let mut out = Vec::with_capacity(samples);
    for k in 0..samples {
        let target = total * (k as f32 / count as f32);
        out.push(t_at_arc(&ts, &lens, target));
    }
    out
}

fn t_at_arc(ts: &[f32], lens: &[f32], target: f32) -> f32 {
    if ts.is_empty() || lens.is_empty() {
        return 0.0;
    }
    let idx = lens.partition_point(|&l| l < target);
    if idx == 0 {
        return ts[0];
    }
    if idx >= lens.len() {
        return *ts.last().unwrap_or(&0.0);
    }
    let l0 = lens[idx - 1];
    let l1 = lens[idx];
    let dt = if (l1 - l0).abs() > 1.0e-9 {
        ((target - l0) / (l1 - l0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    lerp(ts[idx - 1], ts[idx], dt)
}

fn pillars_from_samples(samples: &[SplineSample], spacing_m: f32) -> Vec<Vec3> {
    if samples.is_empty() {
        return Vec::new();
    }
    let spacing = if spacing_m.is_finite() && spacing_m > 0.5 {
        spacing_m
    } else {
        28.0
    };
    let mut out = Vec::new();
    let mut acc = spacing;
    let mut prev: Option<Vec3> = None;
    for s in samples {
        if let Some(p) = prev {
            let dx = s.pos.x - p.x;
            let dz = s.pos.z - p.z;
            acc += (dx * dx + dz * dz).sqrt();
        }
        prev = Some(s.pos);
        if s.is_bridge {
            if acc >= spacing - 1.0e-3 {
                out.push(Vec3::new(s.pos.x, 0.0, s.pos.z));
                acc = 0.0;
            }
        } else {
            acc = spacing;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Built-in 3 km cyberpunk metropolis preset (pure data over the generic blueprint types)
// ---------------------------------------------------------------------------------------------

fn cyberpunk_districts() -> Vec<DistrictDef> {
    #[allow(clippy::too_many_arguments)]
    let d = |id: u16,
             kind: DistrictKind,
             name: &'static str,
             poly: Vec<[f32; 2]>,
             min_h: f32,
             max_h: f32,
             wr: [f32; 2],
             dr: [f32; 2],
             weather: [f32; 2],
             prop: f32,
             sign: f32,
             traffic: f32,
             masses: Vec<(MassingArchetype, f32)>,
             pals: Vec<String>,
             accents: Vec<[f32; 3]>| {
        DistrictDef {
            id: DistrictId(id),
            kind,
            name: name.to_string(),
            polygon_xz: poly,
            min_height_m: min_h,
            max_height_m: max_h,
            parcel_width_range: wr,
            parcel_depth_range: dr,
            weathering_range: weather,
            prop_density: prop,
            sign_density: sign,
            day_traffic_weight: traffic,
            massing_weights: masses,
            material_palette: pals,
            accent_colors: accents,
        }
    };
    vec![
        d(
            0,
            DistrictKind::CorpCore,
            "Corp Core",
            vec![[-900.0, -1500.0], [300.0, -1500.0], [300.0, -300.0], [-900.0, -300.0]],
            18.0,
            290.0,
            [34.0, 56.0],
            [30.0, 52.0],
            [0.15, 0.55],
            0.60,
            0.65,
            0.90,
            vec![
                (MassingArchetype::SteppedSupertall, 3.6),
                (MassingArchetype::TwinSkybridge, 3.0),
                (MassingArchetype::SlopedBladeTower, 3.0),
                (MassingArchetype::CantileveredMegablock, 2.0),
                (MassingArchetype::CourtyardMidrise, 1.5),
                (MassingArchetype::AlleyShopfront, 1.0),
                (MassingArchetype::CivicRotunda, 1.1),
            ],
            vec![
                "curtain_glass".into(),
                "brushed_steel".into(),
                "board_concrete".into(),
                "dark_granite".into(),
                "concrete_gritty".into(),
                "brick_gritty".into(),
            ],
            vec![[0.15, 0.85, 1.0], [0.35, 0.65, 1.0], [0.90, 0.95, 1.0]],
        ),
        d(
            1,
            DistrictKind::NeonMarket,
            "Neon Market",
            vec![[300.0, -1500.0], [1500.0, -1500.0], [1500.0, -300.0], [300.0, -300.0]],
            14.0,
            52.0,
            [18.0, 34.0],
            [16.0, 30.0],
            [0.45, 0.95],
            0.98,
            1.00,
            0.80,
            vec![
                (MassingArchetype::AlleyShopfront, 4.0),
                (MassingArchetype::CourtyardMidrise, 2.5),
                (MassingArchetype::CantileveredMegablock, 1.5),
                (MassingArchetype::TwinSkybridge, 0.8),
            ],
            vec![
                "brick_gritty".into(),
                "concrete_gritty".into(),
                "weathered_metal".into(),
                "tarp_canvas".into(),
                "painted_plaster".into(),
            ],
            vec![
                [1.0, 0.12, 0.62],
                [1.0, 0.46, 0.10],
                [0.10, 0.88, 1.0],
                [0.62, 1.0, 0.16],
            ],
        ),
        d(
            2,
            DistrictKind::TransitPlaza,
            "Transit Plaza",
            vec![[-300.0, -300.0], [300.0, -300.0], [300.0, 300.0], [-300.0, 300.0]],
            18.0,
            150.0,
            [26.0, 46.0],
            [24.0, 42.0],
            [0.20, 0.65],
            0.92,
            0.85,
            1.20,
            vec![
                (MassingArchetype::CivicRotunda, 3.0),
                (MassingArchetype::SlopedBladeTower, 2.5),
                (MassingArchetype::CourtyardMidrise, 1.8),
                (MassingArchetype::SteppedSupertall, 2.0),
                (MassingArchetype::CantileveredMegablock, 1.3),
                (MassingArchetype::TwinSkybridge, 1.0),
                (MassingArchetype::AlleyShopfront, 0.6),
            ],
            vec![
                "concrete_pavers".into(),
                "board_concrete".into(),
                "steel_frame".into(),
                "glass_atrium".into(),
                "sidewalk_pavers".into(),
            ],
            vec![[1.0, 0.86, 0.65], [1.0, 0.55, 0.15], [0.20, 0.80, 1.0]],
        ),
        d(
            3,
            DistrictKind::HarborCanal,
            "Harbor Canal",
            vec![[-1500.0, 300.0], [0.0, 300.0], [0.0, 1500.0], [-1500.0, 1500.0]],
            16.0,
            78.0,
            [20.0, 38.0],
            [18.0, 34.0],
            [0.40, 0.95],
            0.75,
            0.62,
            0.70,
            vec![
                (MassingArchetype::CourtyardMidrise, 3.0),
                (MassingArchetype::SawtoothWarehouse, 2.0),
                (MassingArchetype::AlleyShopfront, 2.0),
                (MassingArchetype::CivicRotunda, 1.2),
            ],
            vec![
                "wet_timber".into(),
                "brick_gritty".into(),
                "corrugated_metal".into(),
                "concrete_gritty".into(),
                "dock_stone".into(),
            ],
            vec![[0.10, 0.80, 0.75], [1.0, 0.50, 0.15], [0.30, 0.90, 0.60]],
        ),
        d(
            4,
            DistrictKind::Megadocks,
            "Megadocks",
            vec![[0.0, 300.0], [1500.0, 300.0], [1500.0, 1500.0], [0.0, 1500.0]],
            10.0,
            72.0,
            [34.0, 56.0],
            [24.0, 44.0],
            [0.50, 1.00],
            0.62,
            0.42,
            0.85,
            vec![
                (MassingArchetype::SawtoothWarehouse, 4.5),
                (MassingArchetype::CantileveredMegablock, 2.0),
                (MassingArchetype::CourtyardMidrise, 1.2),
            ],
            vec![
                "corrugated_metal".into(),
                "rust_steel".into(),
                "concrete_gritty".into(),
                "dock_stone".into(),
                "painted_steel".into(),
            ],
            vec![[1.0, 0.60, 0.10], [1.0, 0.15, 0.10], [0.20, 0.75, 0.90]],
        ),
        d(
            5,
            DistrictKind::TheStacks,
            "The Stacks",
            vec![
                [-1500.0, -1500.0],
                [-900.0, -1500.0],
                [-900.0, -300.0],
                [-300.0, -300.0],
                [-300.0, 300.0],
                [-1500.0, 300.0],
            ],
            16.0,
            108.0,
            [18.0, 32.0],
            [16.0, 28.0],
            [0.50, 1.00],
            0.92,
            0.78,
            0.75,
            vec![
                (MassingArchetype::CourtyardMidrise, 2.6),
                (MassingArchetype::AlleyShopfront, 2.5),
                (MassingArchetype::CantileveredMegablock, 2.6),
                (MassingArchetype::TwinSkybridge, 1.3),
            ],
            vec![
                "brick_gritty".into(),
                "concrete_gritty".into(),
                "painted_plaster".into(),
                "weathered_metal".into(),
                "tarp_canvas".into(),
            ],
            vec![[1.0, 0.55, 0.20], [1.0, 0.85, 0.30], [0.90, 0.20, 0.70]],
        ),
        d(
            6,
            DistrictKind::CliffSkyway,
            "Cliff Skyway",
            vec![[300.0, -300.0], [1500.0, -300.0], [1500.0, 300.0], [300.0, 300.0]],
            20.0,
            180.0,
            [24.0, 42.0],
            [22.0, 38.0],
            [0.20, 0.70],
            0.62,
            0.82,
            0.95,
            vec![
                (MassingArchetype::SlopedBladeTower, 3.2),
                (MassingArchetype::SteppedSupertall, 2.4),
                (MassingArchetype::TwinSkybridge, 2.0),
                (MassingArchetype::CantileveredMegablock, 1.5),
                (MassingArchetype::CourtyardMidrise, 1.2),
                (MassingArchetype::AlleyShopfront, 0.5),
            ],
            vec![
                "curtain_glass".into(),
                "dark_granite".into(),
                "brushed_steel".into(),
                "board_concrete".into(),
                "brick_gritty".into(),
            ],
            vec![[0.60, 0.25, 1.0], [0.25, 0.65, 1.0], [1.0, 0.75, 0.25]],
        ),
    ]
}

fn wp(x: f32, z: f32, y: f32, width: f32, bank: f32, speed: f32) -> SplineWaypoint {
    SplineWaypoint {
        pos: Vec3::new(x, y, z),
        width_m: width,
        bank_rad: bank,
        speed_limit_kmh: speed,
    }
}

fn cyberpunk_highways() -> Vec<HighwaySpline> {
    vec![
        HighwaySpline {
            id: 1,
            name: "Winding Outer Ring Expressway".into(),
            tier: RoadTier::RingExpressway,
            lanes_per_dir: 3,
            closed_loop: true,
            elevated_clearance_m: 0.0,
            waypoints: vec![
                wp(-1050.0, -880.0, 1.5, 24.0, 0.02, 110.0),
                wp(-620.0, -1190.0, 2.0, 24.0, 0.0, 110.0),
                wp(0.0, -1260.0, 2.5, 24.0, 0.0, 110.0),
                wp(640.0, -1180.0, 2.5, 24.0, 0.03, 110.0),
                wp(1120.0, -820.0, 8.0, 24.0, 0.05, 100.0),
                wp(1290.0, -320.0, 13.0, 23.0, 0.06, 95.0),
                wp(1260.0, 260.0, 14.0, 23.0, 0.05, 95.0),
                wp(1120.0, 760.0, 10.0, 24.0, 0.04, 100.0),
                wp(780.0, 1120.0, 6.0, 24.0, 0.02, 105.0),
                wp(300.0, 1240.0, 6.5, 24.0, 0.0, 110.0),
                wp(-260.0, 1210.0, 4.0, 24.0, 0.0, 110.0),
                wp(-820.0, 1090.0, 3.0, 24.0, 0.02, 110.0),
                wp(-1210.0, 680.0, 2.0, 24.0, 0.02, 110.0),
                wp(-1320.0, 120.0, 1.8, 24.0, 0.0, 110.0),
                wp(-1300.0, -430.0, 1.5, 24.0, 0.02, 110.0),
            ],
        },
        HighwaySpline {
            id: 2,
            name: "Elevated Inner Skyway Viaduct".into(),
            tier: RoadTier::ElevatedSkyway,
            lanes_per_dir: 2,
            closed_loop: true,
            elevated_clearance_m: 9.0,
            waypoints: vec![
                wp(-820.0, -760.0, 12.0, 16.0, 0.04, 70.0),
                wp(-560.0, -1080.0, 16.0, 16.0, 0.03, 65.0),
                wp(-300.0, -880.0, 14.0, 16.0, 0.05, 65.0),
                wp(-80.0, -580.0, 11.0, 16.0, 0.04, 65.0),
                wp(220.0, -380.0, 10.0, 16.0, 0.05, 60.0),
                wp(260.0, -60.0, 9.0, 16.0, 0.04, 60.0),
                wp(20.0, 200.0, 10.0, 16.0, 0.05, 60.0),
                wp(-260.0, 20.0, 12.0, 16.0, 0.04, 60.0),
                wp(-280.0, -240.0, 13.0, 16.0, 0.05, 65.0),
                wp(-600.0, -340.0, 15.0, 16.0, 0.04, 65.0),
            ],
        },
        HighwaySpline {
            id: 3,
            name: "Central Transit Boulevard".into(),
            tier: RoadTier::ArterialBoulevard,
            lanes_per_dir: 2,
            closed_loop: false,
            elevated_clearance_m: 0.0,
            waypoints: vec![
                wp(-1420.0, 40.0, 1.0, 18.0, 0.0, 60.0),
                wp(-1050.0, 10.0, 1.0, 18.0, 0.0, 60.0),
                wp(-650.0, -40.0, 1.0, 18.0, 0.0, 60.0),
                wp(-250.0, 0.0, 1.0, 18.0, 0.0, 50.0),
                wp(200.0, 20.0, 1.0, 18.0, 0.0, 50.0),
                wp(620.0, -30.0, 1.0, 18.0, 0.0, 60.0),
                wp(1050.0, 10.0, 1.0, 18.0, 0.0, 60.0),
                wp(1420.0, -20.0, 1.0, 18.0, 0.0, 60.0),
            ],
        },
        HighwaySpline {
            id: 4,
            name: "Dockside Avenue".into(),
            tier: RoadTier::ArterialBoulevard,
            lanes_per_dir: 2,
            closed_loop: false,
            elevated_clearance_m: 0.0,
            waypoints: vec![
                wp(-1420.0, 980.0, 1.5, 18.0, 0.0, 55.0),
                wp(-1050.0, 1060.0, 3.0, 18.0, 0.01, 55.0),
                wp(-720.0, 1110.0, 5.0, 18.0, 0.02, 50.0),
                wp(-420.0, 1120.0, 6.5, 18.0, 0.03, 50.0),
                wp(-180.0, 1120.0, 7.0, 18.0, 0.03, 50.0),
                wp(40.0, 1060.0, 6.5, 18.0, 0.02, 50.0),
                wp(360.0, 1060.0, 4.5, 18.0, 0.01, 55.0),
                wp(760.0, 1180.0, 3.0, 18.0, 0.0, 55.0),
                wp(1420.0, 1220.0, 1.5, 18.0, 0.0, 55.0),
            ],
        },
        HighwaySpline {
            id: 5,
            name: "Cliffside Boulevard".into(),
            tier: RoadTier::ArterialBoulevard,
            lanes_per_dir: 2,
            closed_loop: false,
            elevated_clearance_m: 0.0,
            waypoints: vec![
                wp(900.0, -1420.0, 2.0, 18.0, 0.0, 60.0),
                wp(1000.0, -900.0, 3.0, 18.0, 0.02, 60.0),
                wp(920.0, -400.0, 2.0, 18.0, 0.0, 60.0),
                wp(980.0, 100.0, 2.0, 18.0, 0.0, 60.0),
                wp(1050.0, 420.0, 1.5, 18.0, 0.0, 60.0),
                wp(1120.0, 760.0, 1.5, 18.0, 0.0, 55.0),
                wp(1180.0, 1120.0, 1.5, 18.0, 0.0, 55.0),
            ],
        },
    ]
}

fn cyberpunk_rails() -> Vec<RailSpline> {
    vec![
        RailSpline {
            id: 1,
            name: "Central Mag-Rail Loop".into(),
            closed_loop: true,
            accent_color: [0.25, 0.85, 1.0],
            waypoints: vec![
                Vec3::new(-980.0, 11.0, -520.0),
                Vec3::new(-720.0, 12.0, -1120.0),
                Vec3::new(-150.0, 10.0, -1180.0),
                Vec3::new(520.0, 11.0, -1120.0),
                Vec3::new(980.0, 13.0, -700.0),
                Vec3::new(1040.0, 11.0, -150.0),
                Vec3::new(820.0, 10.0, 270.0),
                Vec3::new(170.0, 9.0, 262.0),
                Vec3::new(-265.0, 8.0, 262.0),
                Vec3::new(-745.0, 10.0, 245.0),
                Vec3::new(-1000.0, 11.0, -120.0),
            ],
            station_ts: vec![
                (0.12, "Corp Core Central".into()),
                (0.66, "Transit Plaza Interchange".into()),
            ],
        },
        RailSpline {
            id: 2,
            name: "Harbor Mag-Rail Loop".into(),
            closed_loop: true,
            accent_color: [1.0, 0.48, 0.16],
            waypoints: vec![
                Vec3::new(-1050.0, 9.0, 620.0),
                Vec3::new(-780.0, 10.0, 420.0),
                Vec3::new(-320.0, 10.0, 520.0),
                Vec3::new(180.0, 10.0, 620.0),
                Vec3::new(680.0, 9.0, 520.0),
                Vec3::new(980.0, 9.0, 760.0),
                Vec3::new(1060.0, 8.0, 1120.0),
                Vec3::new(720.0, 9.0, 1360.0),
                Vec3::new(220.0, 10.0, 1180.0),
                Vec3::new(-250.0, 10.0, 1320.0),
                Vec3::new(-760.0, 9.0, 1240.0),
                Vec3::new(-1100.0, 8.0, 920.0),
            ],
            station_ts: vec![
                (0.22, "Harbor Canal Terminal".into()),
                (0.72, "Megadocks Freight".into()),
            ],
        },
    ]
}

fn cyberpunk_waterways() -> Vec<WaterwaySpline> {
    vec![WaterwaySpline {
        id: 1,
        name: "Winding Southern Harbor Canal".into(),
        water_y: -1.8,
        waypoints: vec![
            (Vec3::new(-700.0, -1.8, 860.0), 30.0),
            (Vec3::new(-543.0, -1.8, 979.0), 34.0),
            (Vec3::new(-325.0, -1.8, 965.0), 30.0),
            (Vec3::new(-193.0, -1.8, 1139.0), 36.0),
            (Vec3::new(0.0, -1.8, 1180.0), 34.0),
            (Vec3::new(193.0, -1.8, 1221.0), 38.0),
            (Vec3::new(375.0, -1.8, 1395.0), 36.0),
            (Vec3::new(507.0, -1.8, 1381.0), 32.0),
            (Vec3::new(700.0, -1.8, 1500.0), 30.0),
        ],
    }]
}

const WATER_STREET_KEEP_M: f32 = 12.0;

fn district_kind_at(districts: &[DistrictDef], x: f32, z: f32) -> DistrictKind {
    for d in districts {
        if d.contains_xz(x, z) {
            return d.kind;
        }
    }
    DistrictKind::Custom(0)
}

fn grid_street_profile(
    kind: DistrictKind,
    cx: i32,
    cz: i32,
    horizontal: bool,
) -> (RoadTier, u8, f32, f32) {
    let even = if horizontal { cz % 2 == 0 } else { cx % 2 == 0 };
    match kind {
        DistrictKind::CorpCore => {
            if even {
                (RoadTier::ArterialBoulevard, 2, 18.0, 55.0)
            } else {
                (RoadTier::LocalStreet, 1, 11.5, 40.0)
            }
        }
        DistrictKind::NeonMarket => {
            if horizontal && !even {
                (RoadTier::ServiceAlley, 1, 5.6, 20.0)
            } else {
                (RoadTier::LocalStreet, 1, 9.0, 35.0)
            }
        }
        DistrictKind::TransitPlaza => (RoadTier::LocalStreet, 1, 10.5, 38.0),
        DistrictKind::HarborCanal => (RoadTier::LocalStreet, 1, 10.0, 36.0),
        DistrictKind::Megadocks => {
            if even {
                (RoadTier::ArterialBoulevard, 2, 18.0, 55.0)
            } else {
                (RoadTier::ArterialBoulevard, 2, 14.0, 50.0)
            }
        }
        DistrictKind::TheStacks => {
            if horizontal && !even {
                (RoadTier::LocalStreet, 1, 10.0, 35.0)
            } else {
                (RoadTier::ArterialBoulevard, 2, 13.0, 45.0)
            }
        }
        DistrictKind::CliffSkyway => (RoadTier::LocalStreet, 1, 11.0, 42.0),
        DistrictKind::Custom(_) => (RoadTier::LocalStreet, 1, 9.0, 35.0),
    }
}

fn water_blocks_point(p: Vec2, water_segs: &[(Vec2, Vec2, f32)], margin: f32) -> bool {
    for &(a, b, half_w) in water_segs {
        if point_segment_distance(p, a, b) <= half_w + margin {
            return true;
        }
    }
    false
}

fn grid_street_runs(
    a: Vec2,
    b: Vec2,
    water_segs: &[(Vec2, Vec2, f32)],
    margin: f32,
) -> Vec<(Vec2, Vec2)> {
    let len = (b - a).length();
    if !len.is_finite() || len < 18.0 {
        return Vec::new();
    }
    let steps = ((len / 2.0).ceil().max(1.0) as usize).min(4096);
    let mut runs = Vec::new();
    let mut run_start: Option<Vec2> = None;
    let mut prev_clear = false;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let p = a.lerp(b, t);
        let blocked = water_blocks_point(p, water_segs, margin);
        if !blocked {
            if !prev_clear {
                run_start = Some(p);
            }
            prev_clear = true;
        } else {
            if prev_clear {
                if let Some(s) = run_start.take() {
                    let end = a.lerp(b, (i as f32 - 1.0) / steps as f32);
                    if (end - s).length() >= 24.0 {
                        runs.push((s, end));
                    }
                }
            }
            prev_clear = false;
        }
    }
    if prev_clear {
        if let Some(s) = run_start.take() {
            if (b - s).length() >= 24.0 {
                runs.push((s, b));
            }
        }
    }
    runs
}

fn nearest_grid_intersection(
    p: Vec2,
    min_dist: f32,
    max_dist: f32,
    avoid_roundabout: bool,
) -> Option<Vec2> {
    let mut best: Option<(f32, Vec2)> = None;
    for cz in 0..24 {
        for cx in 0..24 {
            let x = -1500.0 + (cx as f32 + 0.5) * 125.0;
            let z = -1500.0 + (cz as f32 + 0.5) * 125.0;
            if x.abs() > 1400.0 || z.abs() > 1400.0 {
                continue;
            }
            let q = Vec2::new(x, z);
            if avoid_roundabout && q.length() < 90.0 {
                continue;
            }
            let d = (q - p).length();
            if d < min_dist || d > max_dist {
                continue;
            }
            if best.map_or(true, |(bd, _)| d < bd) {
                best = Some((d, q));
            }
        }
    }
    best.map(|(_, q)| q)
}

fn cyberpunk_streets(
    districts: &[DistrictDef],
    highways: &[HighwaySpline],
    waterways: &[WaterwaySpline],
) -> Vec<HighwaySpline> {
    let mut out: Vec<HighwaySpline> = Vec::new();
    let mut next_grid_id: u32 = 100_000;
    let mut next_special_id: u32 = 50_000;
    let mut next_ramp_id: u32 = 60_000;

    // Water exclusion corridor segments for clipping ground grid streets at the canal banks.
    let mut water_segs: Vec<(Vec2, Vec2, f32)> = Vec::new();
    for w in waterways {
        let samples = w.sample_uniform(10.0);
        for pair in samples.windows(2) {
            let a = Vec2::new(pair[0].pos.x, pair[0].pos.z);
            let b = Vec2::new(pair[1].pos.x, pair[1].pos.z);
            let half_w = 0.5 * (pair[0].width_m + pair[1].width_m);
            water_segs.push((a, b, half_w));
        }
    }

    // Per-cell 125 m grid streets: continuous across cell boundaries and tailored per district.
    let cell_m = 125.0f32;
    let origin = -1500.0f32;
    for cz in 0..24 {
        for cx in 0..24 {
            let center_x = origin + (cx as f32 + 0.5) * cell_m;
            let center_z = origin + (cz as f32 + 0.5) * cell_m;
            let kind = district_kind_at(districts, center_x, center_z);
            let min_x = origin + cx as f32 * cell_m;
            let max_x = min_x + cell_m;
            let min_z = origin + cz as f32 * cell_m;
            let max_z = min_z + cell_m;

            let (h_tier, h_lanes, h_width, h_speed) =
                grid_street_profile(kind, cx, cz, true);
            for (a, b) in grid_street_runs(
                Vec2::new(min_x, center_z),
                Vec2::new(max_x, center_z),
                &water_segs,
                WATER_STREET_KEEP_M,
            ) {
                let name = match h_tier {
                    RoadTier::ArterialBoulevard => "District Avenue",
                    RoadTier::ServiceAlley => "Service Alley",
                    _ => "District Cross Street",
                };
                out.push(HighwaySpline {
                    id: next_grid_id,
                    name: format!("{name} {},{}", cx, cz),
                    tier: h_tier,
                    lanes_per_dir: h_lanes,
                    closed_loop: false,
                    elevated_clearance_m: 0.0,
                    waypoints: vec![
                        wp(a.x, a.y, 0.0, h_width, 0.0, h_speed),
                        wp(b.x, b.y, 0.0, h_width, 0.0, h_speed),
                    ],
                });
                next_grid_id += 1;
            }

            let (v_tier, v_lanes, v_width, v_speed) =
                grid_street_profile(kind, cx, cz, false);
            for (a, b) in grid_street_runs(
                Vec2::new(center_x, min_z),
                Vec2::new(center_x, max_z),
                &water_segs,
                WATER_STREET_KEEP_M,
            ) {
                let name = match v_tier {
                    RoadTier::ArterialBoulevard => "District Avenue",
                    RoadTier::ServiceAlley => "Service Alley",
                    _ => "District Cross Street",
                };
                out.push(HighwaySpline {
                    id: next_grid_id,
                    name: format!("{name} {},{} V", cx, cz),
                    tier: v_tier,
                    lanes_per_dir: v_lanes,
                    closed_loop: false,
                    elevated_clearance_m: 0.0,
                    waypoints: vec![
                        wp(a.x, a.y, 0.0, v_width, 0.0, v_speed),
                        wp(b.x, b.y, 0.0, v_width, 0.0, v_speed),
                    ],
                });
                next_grid_id += 1;
            }
        }
    }

    // Continuous North & South canal embankment boulevards following both banks.
    for w in waterways.iter() {
        let samples = w.sample_uniform(22.0);
        if samples.len() < 2 {
            continue;
        }
        for (side_idx, side) in [-1.0f32, 1.0f32].into_iter().enumerate() {
            let mut wps = Vec::new();
            for s in &samples {
                let off = s.width_m * 0.5 + WATER_STREET_KEEP_M;
                let px = (s.pos.x + s.right_xz[0] * side * off).clamp(-1485.0, 1485.0);
                let pz = (s.pos.z + s.right_xz[1] * side * off).clamp(-1485.0, 1485.0);
                wps.push(wp(px, pz, 0.0, 12.0, 0.0, 45.0));
            }
            out.push(HighwaySpline {
                id: next_special_id,
                name: if side_idx == 0 {
                    format!("South Embankment Boulevard {}", w.id)
                } else {
                    format!("North Embankment Boulevard {}", w.id)
                },
                tier: RoadTier::ArterialBoulevard,
                lanes_per_dir: 1,
                closed_loop: false,
                elevated_clearance_m: 0.0,
                waypoints: wps,
            });
            next_special_id += 1;
        }
    }

    // Megadocks freight dockyard perimeter loop (north of the canal channel).
    if let Some(docks) = districts
        .iter()
        .find(|d| d.kind == DistrictKind::Megadocks)
    {
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for p in &docks.polygon_xz {
            min_x = min_x.min(p[0]);
            max_x = max_x.max(p[0]);
            min_z = min_z.min(p[1]);
            max_z = max_z.max(p[1]);
        }
        if min_x.is_finite() && max_x > min_x + 250.0 {
            let x0 = min_x + 75.0;
            let x1 = max_x - 75.0;
            let z0 = min_z + 70.0;
            let z1 = (min_z + 720.0).min(max_z - 130.0);
            let loop_pts = [
                (x0, z0),
                (0.5 * (x0 + x1), z0 - 12.0),
                (x1, z0),
                (x1 + 10.0, 0.5 * (z0 + z1)),
                (x1, z1),
                (0.5 * (x0 + x1), z1 + 12.0),
                (x0, z1),
                (x0 - 10.0, 0.5 * (z0 + z1)),
            ];
            let wps = loop_pts
                .iter()
                .map(|&(x, z)| wp(x.clamp(-1485.0, 1485.0), z.clamp(-1485.0, 1485.0), 0.0, 15.0, 0.0, 50.0))
                .collect();
            out.push(HighwaySpline {
                id: next_special_id,
                name: "Megadocks Dockyard Loop".into(),
                tier: RoadTier::ArterialBoulevard,
                lanes_per_dir: 1,
                closed_loop: true,
                elevated_clearance_m: 0.0,
                waypoints: wps,
            });
            next_special_id += 1;
        }
    }

    // The Stacks: terraced brutalist avenues weaving through the megablock footprints.
    if let Some(stacks) = districts.iter().find(|d| d.kind == DistrictKind::TheStacks) {
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for p in &stacks.polygon_xz {
            min_x = min_x.min(p[0]);
            max_x = max_x.max(p[0]);
            min_z = min_z.min(p[1]);
            max_z = max_z.max(p[1]);
        }
        if min_x.is_finite() {
            let mut weave_ns = |x_base: f32, phase: f32, id: u32, name: &str| {
                let mut wps = Vec::new();
                for k in 0..=10 {
                    let f = k as f32 / 10.0;
                    let z = lerp(min_z + 60.0, 235.0, f);
                    let x = x_base + 70.0 * (f * TAU * 0.9 + phase).sin();
                    wps.push(wp(x.clamp(-1470.0, 430.0), z, 0.0, 12.0, 0.0, 42.0));
                }
                out.push(HighwaySpline {
                    id,
                    name: name.to_string(),
                    tier: RoadTier::ArterialBoulevard,
                    lanes_per_dir: 1,
                    closed_loop: false,
                    elevated_clearance_m: 0.0,
                    waypoints: wps,
                });
            };
            let id_a = next_special_id;
            next_special_id += 1;
            weave_ns(-1150.0, 0.0, id_a, "Stack Terrace West Avenue");
            let id_b = next_special_id;
            next_special_id += 1;
            weave_ns(-560.0, 1.7, id_b, "Stack Terrace East Avenue");
            let mut wps_ew = Vec::new();
            for k in 0..=10 {
                let f = k as f32 / 10.0;
                let x = lerp(-1440.0, -340.0, f);
                let z = -40.0 + 130.0 * (f * TAU * 0.8 + 0.6).sin();
                wps_ew.push(wp(x, z.clamp(-255.0, 255.0), 0.0, 12.0, 0.0, 42.0));
            }
            out.push(HighwaySpline {
                id: next_special_id,
                name: "Stack Terrace Cross Avenue".into(),
                tier: RoadTier::ArterialBoulevard,
                lanes_per_dir: 1,
                closed_loop: false,
                elevated_clearance_m: 0.0,
                waypoints: wps_ew,
            });
            next_special_id += 1;
        }
    }

    // Transit Plaza central roundabout hub + 8 radial avenues converging into it.
    let hub = Vec2::new(0.0, 0.0);
    let hub_r = 34.0f32;
    let mut round_wps = Vec::new();
    for k in 0..16 {
        let ang = k as f32 / 16.0 * TAU;
        round_wps.push(wp(
            hub.x + hub_r * ang.cos(),
            hub.y + hub_r * ang.sin(),
            0.0,
            14.0,
            0.0,
            30.0,
        ));
    }
    out.push(HighwaySpline {
        id: next_special_id,
        name: "Transit Plaza Roundabout".into(),
        tier: RoadTier::ArterialBoulevard,
        lanes_per_dir: 1,
        closed_loop: true,
        elevated_clearance_m: 0.0,
        waypoints: round_wps,
    });
    next_special_id += 1;
    for k in 0..8 {
        let ang = k as f32 / 8.0 * TAU;
        let dir = Vec2::new(ang.cos(), ang.sin());
        let wps = vec![
            wp(hub.x + dir.x * hub_r, hub.y + dir.y * hub_r, 0.0, 16.0, 0.0, 45.0),
            wp(hub.x + dir.x * 190.0, hub.y + dir.y * 190.0, 0.0, 16.0, 0.0, 45.0),
            wp(hub.x + dir.x * 380.0, hub.y + dir.y * 380.0, 0.0, 16.0, 0.0, 45.0),
        ];
        out.push(HighwaySpline {
            id: next_special_id,
            name: format!("Transit Radial Avenue {}", k + 1),
            tier: RoadTier::ArterialBoulevard,
            lanes_per_dir: 2,
            closed_loop: false,
            elevated_clearance_m: 0.0,
            waypoints: wps,
        });
        next_special_id += 1;
    }

    // Cliff Skyway scenic switchback linking the coastal highway into the central grid.
    if let Some(coastal) = highways
        .iter()
        .find(|h| h.name.to_ascii_lowercase().contains("cliffside"))
    {
        let start = coastal.sample(0.50).pos;
        let end = Vec2::new(437.5, -187.5);
        let sw = vec![
            wp(start.x, start.z, start.y.max(1.5), 12.0, 0.0, 42.0),
            wp(820.0, -40.0, 2.0, 12.0, 0.0, 42.0),
            wp(660.0, 45.0, 1.2, 12.0, 0.0, 42.0),
            wp(760.0, -140.0, 0.8, 12.0, 0.0, 42.0),
            wp(560.0, -255.0, 0.4, 12.0, 0.0, 42.0),
            wp(end.x, end.y, 0.0, 12.0, 0.0, 42.0),
        ];
        out.push(HighwaySpline {
            id: next_special_id,
            name: "Cliff Skyway Switchback".into(),
            tier: RoadTier::ArterialBoulevard,
            lanes_per_dir: 1,
            closed_loop: false,
            elevated_clearance_m: 0.0,
            waypoints: sw,
        });
    }

    // Highway on-ramps / off-ramps smoothly connecting the Ring Expressway and Inner Skyway to the
    // surface grid intersections.
    let junction_specs: &[(u32, f32, &str, f32, f32)] = &[
        (1, 0.05, "Outer Ring On-Ramp North", 45.0, 150.0),
        (1, 0.28, "Outer Ring Off-Ramp East", 45.0, 150.0),
        (1, 0.50, "Outer Ring On-Ramp South", 45.0, 150.0),
        (1, 0.76, "Outer Ring Off-Ramp West", 45.0, 150.0),
        (2, 0.10, "Inner Skyway On-Ramp", 100.0, 230.0),
        (2, 0.38, "Inner Skyway Off-Ramp", 100.0, 230.0),
        (2, 0.64, "Inner Skyway On-Ramp B", 100.0, 230.0),
        (2, 0.88, "Inner Skyway Off-Ramp B", 100.0, 230.0),
    ];
    for &(highway_id, t, name, min_d, max_d) in junction_specs {
        let Some(hw) = highways.iter().find(|h| h.id == highway_id) else {
            continue;
        };
        let s = hw.sample(t);
        let start = Vec2::new(s.pos.x, s.pos.z);
        let Some(target) = nearest_grid_intersection(start, min_d, max_d, true) else {
            continue;
        };
        if water_blocks_point(target, &water_segs, 10.0) {
            continue;
        }
        let flat = target - start;
        let flen = flat.length();
        if !flen.is_finite() || flen < 35.0 {
            continue;
        }
        let dir = flat / flen;
        let right = Vec2::new(-dir.y, dir.x);
        let bend = if s.pos.y > 5.0 { 22.0 } else { 8.0 };
        let p1 = start + dir * (flen * 0.32) + right * bend;
        let p2 = start + dir * (flen * 0.68) + right * (bend * 0.55);
        let mut clear = true;
        for p in [p1, p2, target] {
            if water_blocks_point(p, &water_segs, 4.0) {
                clear = false;
                break;
            }
        }
        if !clear {
            continue;
        }
        let y0 = s.pos.y.max(0.0);
        out.push(HighwaySpline {
            id: next_ramp_id,
            name: name.to_string(),
            tier: RoadTier::ArterialBoulevard,
            lanes_per_dir: 1,
            closed_loop: false,
            elevated_clearance_m: y0,
            waypoints: vec![
                wp(start.x, start.y, y0, 10.0, 0.0, 45.0),
                wp(p1.x, p1.y, y0 * 0.62, 10.0, 0.0, 45.0),
                wp(p2.x, p2.y, y0 * 0.22, 10.0, 0.0, 45.0),
                wp(target.x, target.y, 0.0, 10.0, 0.0, 45.0),
            ],
        });
        next_ramp_id += 1;
    }

    out
}

// ---------------------------------------------------------------------------------------------
// Generic RoadGraph builder
// ---------------------------------------------------------------------------------------------

struct GraphPolyline {
    pts: Vec<Vec3>,
    cum: Vec<f32>,
    widths: Vec<f32>,
    speeds: Vec<f32>,
    total: f32,
    tier: RoadTier,
    lanes_per_dir: u8,
    is_roundabout: bool,
}

impl GraphPolyline {
    fn point_at(&self, d: f32) -> (Vec3, f32, f32) {
        let n = self.pts.len();
        if n == 0 {
            return (Vec3::ZERO, 8.0, 60.0);
        }
        if n == 1 || self.total <= 1.0e-4 {
            return (self.pts[0], self.widths[0], self.speeds[0]);
        }
        let d = d.clamp(0.0, self.total);
        let idx = self.cum.partition_point(|&c| c < d).clamp(1, n - 1);
        let c0 = self.cum[idx - 1];
        let c1 = self.cum[idx];
        let t = if (c1 - c0).abs() > 1.0e-6 {
            ((d - c0) / (c1 - c0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (
            self.pts[idx - 1].lerp(self.pts[idx], t),
            lerp(self.widths[idx - 1], self.widths[idx], t),
            lerp(self.speeds[idx - 1], self.speeds[idx], t),
        )
    }
}

#[derive(Clone, Copy)]
struct GraphSeg {
    poly: usize,
    a: Vec2,
    b: Vec2,
    y0: f32,
    y1: f32,
    cum0: f32,
    len: f32,
}

fn build_road_graph(bp: &CityBlueprint) -> RoadGraph {
    let mut polylines: Vec<GraphPolyline> = Vec::new();
    let mut push_spline = |spline: &HighwaySpline| {
        let mut samples = spline.sample_uniform(SAMPLE_STEP_M);
        if samples.is_empty() {
            return;
        }
        if spline.closed_loop && samples.len() >= 2 {
            let first = samples[0];
            samples.push(first);
        }
        if samples.len() < 2 {
            return;
        }
        let mut pts = Vec::with_capacity(samples.len());
        let mut cum = Vec::with_capacity(samples.len());
        let mut widths = Vec::with_capacity(samples.len());
        let mut speeds = Vec::with_capacity(samples.len());
        let mut acc = 0.0f32;
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for (i, s) in samples.iter().enumerate() {
            if i > 0 {
                let d = (s.pos - samples[i - 1].pos).length();
                if d.is_finite() {
                    acc += d;
                }
            }
            pts.push(s.pos);
            cum.push(acc);
            widths.push(s.width_m.max(1.0));
            speeds.push(s.speed_limit_kmh.max(5.0));
            min_x = min_x.min(s.pos.x);
            max_x = max_x.max(s.pos.x);
            min_z = min_z.min(s.pos.z);
            max_z = max_z.max(s.pos.z);
        }
        let diag = ((max_x - min_x).powi(2) + (max_z - min_z).powi(2)).sqrt();
        let is_roundabout = spline.closed_loop && diag.is_finite() && diag < 190.0 && spline.tier != RoadTier::RingExpressway;
        polylines.push(GraphPolyline {
            pts,
            cum,
            widths,
            speeds,
            total: acc,
            tier: spline.tier,
            lanes_per_dir: spline.lanes_per_dir.max(1),
            is_roundabout,
        });
    };
    for h in &bp.highways {
        push_spline(h);
    }
    for s in &bp.streets {
        push_spline(s);
    }

    let mut segs: Vec<GraphSeg> = Vec::new();
    for (pi, poly) in polylines.iter().enumerate() {
        for j in 0..poly.pts.len().saturating_sub(1) {
            let a = poly.pts[j];
            let b = poly.pts[j + 1];
            let len = (b - a).length();
            if !len.is_finite() || len < 1.0e-4 {
                continue;
            }
            segs.push(GraphSeg {
                poly: pi,
                a: Vec2::new(a.x, a.z),
                b: Vec2::new(b.x, b.z),
                y0: a.y,
                y1: b.y,
                cum0: poly.cum[j],
                len,
            });
        }
    }

    const SEG_BUCKET: f32 = 24.0;
    let mut seg_hash: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
    for (si, seg) in segs.iter().enumerate() {
        let x0 = seg.a.x.min(seg.b.x) - 0.1;
        let x1 = seg.a.x.max(seg.b.x) + 0.1;
        let z0 = seg.a.y.min(seg.b.y) - 0.1;
        let z1 = seg.a.y.max(seg.b.y) + 0.1;
        let ix0 = (x0 / SEG_BUCKET).floor() as i32;
        let ix1 = (x1 / SEG_BUCKET).floor() as i32;
        let iz0 = (z0 / SEG_BUCKET).floor() as i32;
        let iz1 = (z1 / SEG_BUCKET).floor() as i32;
        for iz in iz0..=iz1 {
            for ix in ix0..=ix1 {
                seg_hash.entry((ix, iz)).or_default().push(si);
            }
        }
    }

    let mut splits: Vec<Vec<f32>> = polylines
        .iter()
        .map(|p| vec![0.0, p.total])
        .collect();

    // Segment/segment crossings at compatible elevation.
    for (si, s) in segs.iter().enumerate() {
        let x0 = s.a.x.min(s.b.x) - 0.05;
        let x1 = s.a.x.max(s.b.x) + 0.05;
        let z0 = s.a.y.min(s.b.y) - 0.05;
        let z1 = s.a.y.max(s.b.y) + 0.05;
        let ix0 = (x0 / SEG_BUCKET).floor() as i32;
        let ix1 = (x1 / SEG_BUCKET).floor() as i32;
        let iz0 = (z0 / SEG_BUCKET).floor() as i32;
        let iz1 = (z1 / SEG_BUCKET).floor() as i32;
        for iz in iz0..=iz1 {
            for ix in ix0..=ix1 {
                let Some(list) = seg_hash.get(&(ix, iz)) else {
                    continue;
                };
                for &oi in list {
                    if oi <= si {
                        continue;
                    }
                    let o = &segs[oi];
                    if o.poly == s.poly {
                        continue;
                    }
                    if let Some((_, t, u)) = segment_intersection_2d(s.a, s.b, o.a, o.b) {
                        let ys = lerp(s.y0, s.y1, t);
                        let yo = lerp(o.y0, o.y1, u);
                        if (ys - yo).abs() > 1.5 {
                            continue;
                        }
                        splits[s.poly].push(s.cum0 + t * s.len);
                        splits[o.poly].push(o.cum0 + u * o.len);
                    }
                }
            }
        }
    }

    // Endpoint-to-segment T junctions / shared boundaries / ramp landings.
    for (pi, poly) in polylines.iter().enumerate() {
        if poly.pts.is_empty() {
            continue;
        }
        for ep_idx in [0usize, poly.pts.len() - 1] {
            let p = poly.pts[ep_idx];
            let p2 = Vec2::new(p.x, p.z);
            let bx = (p.x / SEG_BUCKET).floor() as i32;
            let bz = (p.z / SEG_BUCKET).floor() as i32;
            for iz in (bz - 1)..=(bz + 1) {
                for ix in (bx - 1)..=(bx + 1) {
                    let Some(list) = seg_hash.get(&(ix, iz)) else {
                        continue;
                    };
                    for &oi in list {
                        let o = &segs[oi];
                        if o.poly == pi {
                            continue;
                        }
                        let ab = o.b - o.a;
                        let len2 = ab.length_squared();
                        if len2 <= 1.0e-8 {
                            continue;
                        }
                        let t = ((p2 - o.a).dot(ab) / len2).clamp(0.0, 1.0);
                        let q = o.a + ab * t;
                        if (p2 - q).length() <= 2.6 {
                            let yq = lerp(o.y0, o.y1, t);
                            if (p.y - yq).abs() <= 2.6 {
                                splits[o.poly].push(o.cum0 + t * o.len);
                            }
                        }
                    }
                }
            }
        }
    }

    let mut node_pos: Vec<Vec3> = Vec::new();
    let mut node_round: Vec<bool> = Vec::new();
    let mut node_hash: BTreeMap<(i32, i32), Vec<u32>> = BTreeMap::new();
    let mut get_node = |pos: Vec3, round: bool, node_pos: &mut Vec<Vec3>, node_round: &mut Vec<bool>, node_hash: &mut BTreeMap<(i32, i32), Vec<u32>>| -> u32 {
        const NODE_BUCKET: f32 = 8.0;
        let bx = (pos.x / NODE_BUCKET).floor() as i32;
        let bz = (pos.z / NODE_BUCKET).floor() as i32;
        for iz in (bz - 1)..=(bz + 1) {
            for ix in (bx - 1)..=(bx + 1) {
                if let Some(list) = node_hash.get(&(ix, iz)) {
                    for &nid in list {
                        let q = node_pos[nid as usize];
                        if (q.x - pos.x).powi(2) + (q.z - pos.z).powi(2) <= 2.6 * 2.6
                            && (q.y - pos.y).abs() <= 2.2
                        {
                            if round {
                                node_round[nid as usize] = true;
                            }
                            return nid;
                        }
                    }
                }
            }
        }
        let id = node_pos.len() as u32;
        node_pos.push(pos);
        node_round.push(round);
        node_hash.entry((bx, bz)).or_default().push(id);
        id
    };

    let mut poly_chain: Vec<Vec<(f32, u32)>> = Vec::with_capacity(polylines.len());
    for (pi, poly) in polylines.iter().enumerate() {
        let mut sp = splits[pi].clone();
        sp.sort_by(|a, b| a.total_cmp(b));
        sp.dedup_by(|a, b| (*a - *b).abs() <= 0.45);
        if sp.is_empty() || *sp.first().unwrap() > 0.2 {
            sp.insert(0, 0.0);
        }
        if *sp.last().unwrap() < poly.total - 0.2 {
            sp.push(poly.total);
        }
        let mut chain = Vec::with_capacity(sp.len());
        for d in sp {
            let (pos, _, _) = poly.point_at(d);
            let nid = get_node(
                pos,
                poly.is_roundabout,
                &mut node_pos,
                &mut node_round,
                &mut node_hash,
            );
            chain.push((d, nid));
        }
        poly_chain.push(chain);
    }

    let mut edges: Vec<RoadEdge> = Vec::new();
    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); node_pos.len()];
    for (pi, chain) in poly_chain.iter().enumerate() {
        let poly = &polylines[pi];
        for w in chain.windows(2) {
            let (d0, from) = w[0];
            let (d1, to) = w[1];
            if from == to {
                continue;
            }
            let length = d1 - d0;
            if !length.is_finite() || length < 0.8 {
                continue;
            }
            let (_, w0, s0) = poly.point_at(d0);
            let (_, w1, s1) = poly.point_at(d1);
            let mut waypoints = Vec::new();
            for j in 0..poly.pts.len() {
                let cd = poly.cum[j];
                if cd > d0 + 0.6 && cd < d1 - 0.6 {
                    let p = poly.pts[j];
                    if waypoints.last().map_or(true, |q: &Vec3| (*q - p).length() > 0.25) {
                        waypoints.push(p);
                    }
                }
            }
            let id = edges.len() as u32;
            edges.push(RoadEdge {
                id,
                from,
                to,
                tier: poly.tier,
                lanes_per_dir: poly.lanes_per_dir,
                width_m: 0.5 * (w0 + w1),
                speed_limit_kmh: 0.5 * (s0 + s1),
                length_m: length,
                waypoints,
            });
            adj[from as usize].push(id);
            adj[to as usize].push(id);
        }
    }

    let mut nodes: Vec<RoadNode> = Vec::with_capacity(node_pos.len());
    for (i, &pos) in node_pos.iter().enumerate() {
        let district = bp.district_id_at(pos.x, pos.z).unwrap_or(DistrictId(0));
        let is_roundabout = node_round[i];
        let mut connected_edges = adj[i].clone();
        connected_edges.sort_unstable();
        let is_signalized =
            !is_roundabout && pos.y < 3.0 && connected_edges.len() >= 3;
        nodes.push(RoadNode {
            id: i as u32,
            pos,
            is_signalized,
            is_roundabout,
            district,
            connected_edges,
        });
    }
    let total_km: f32 = edges.iter().map(|e| e.length_m).sum::<f32>() / 1000.0;
    RoadGraph {
        nodes,
        edges,
        total_road_km: total_km,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::Instant;

    fn all_cells(blueprint: &CityBlueprint) -> Vec<CellCoord> {
        let (nx, nz) = blueprint.grid_dimensions();
        let mut cells = Vec::new();
        for z in 0..nz {
            for x in 0..nx {
                cells.push(CellCoord::new(x, z));
            }
        }
        cells
    }

    #[test]
    fn preset_blueprint_is_bit_deterministic() {
        let a = CityBlueprint::cyberpunk_metropolis_3km(42);
        let b = CityBlueprint::cyberpunk_metropolis_3km(42);
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "blueprint data must match bit for bit");
        assert_eq!(a.bridges(), b.bridges());
        for cell in [
            CellCoord::new(0, 0),
            CellCoord::new(11, 11),
            CellCoord::new(12, 12),
            CellCoord::new(20, 20),
            CellCoord::new(23, 23),
        ] {
            for lod in [CellLod::Far, CellLod::Mid, CellLod::Near] {
                assert_eq!(a.generate_cell(cell, lod), b.generate_cell(cell, lod));
            }
        }
        let other_seed = CityBlueprint::cyberpunk_metropolis_3km(43);
        assert_ne!(
            a.generate_cell(CellCoord::new(10, 10), CellLod::Near),
            other_seed.generate_cell(CellCoord::new(10, 10), CellLod::Near),
            "different seeds should vary building identity"
        );
    }

    #[test]
    fn preset_has_seven_districts_and_expected_infrastructure() {
        let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
        assert_eq!(bp.grid_dimensions(), (24, 24));
        assert_eq!(bp.size_m, 3000.0);
        assert_eq!(bp.cell_size_m, 125.0);
        assert_eq!(bp.districts.len(), 7);
        let kinds: BTreeSet<DistrictKind> = bp.districts.iter().map(|d| d.kind).collect();
        for k in [
            DistrictKind::CorpCore,
            DistrictKind::NeonMarket,
            DistrictKind::TransitPlaza,
            DistrictKind::HarborCanal,
            DistrictKind::Megadocks,
            DistrictKind::TheStacks,
            DistrictKind::CliffSkyway,
        ] {
            assert!(kinds.contains(&k), "missing district kind {k:?}");
        }
        assert_eq!(bp.highways.len(), 5);
        assert_eq!(bp.rails.len(), 2);
        assert_eq!(bp.waterways.len(), 1);
        let stations: usize = bp.rails.iter().map(|r| r.station_ts.len()).sum();
        assert_eq!(stations, 4);
        assert!(bp.rails.iter().all(|r| r.closed_loop));
        assert_eq!(
            bp.bridges().len(),
            3,
            "expected exactly 3 auto-detected bridges, got {:?}",
            bp.bridges()
        );
        let kinds: BTreeSet<BridgeKind> = bp.bridges().iter().map(|b| b.kind).collect();
        assert!(kinds.contains(&BridgeKind::Suspension));
        assert!(kinds.contains(&BridgeKind::TrussRailRoad));
        assert!(kinds.contains(&BridgeKind::UrbanArch));
        assert_eq!(bp.bridges(), bp.detect_bridge_crossings().as_slice());

        // Spline sampling exposes bridge/tunnel, bank, width and curvature signals.
        let ring = &bp.highways[0];
        let samples = ring.sample_uniform(25.0);
        assert!(samples.len() > 100);
        assert!(samples.iter().any(|s| s.is_bridge));
        assert!(samples.iter().any(|s| !s.is_bridge));
        assert!(samples.iter().all(|s| s.pos.is_finite() && s.tangent.is_finite() && s.right.is_finite()));
        assert!(samples.iter().all(|s| s.width_m > 0.0 && s.speed_limit_kmh > 0.0));
        assert!(samples.iter().all(|s| s.curvature >= 0.0 && s.curvature.is_finite()));
        assert!(!ring.pillar_positions().is_empty());
        let station_positions: usize = bp.rails.iter().map(|r| r.station_positions().len()).sum();
        assert_eq!(station_positions, 4);

        // Central Transit Plaza covers the world origin.
        let center_id = bp.district_id_at(0.0, 0.0);
        assert!(center_id.is_some());
        assert_eq!(
            bp.district_by_id(center_id.unwrap()).unwrap().kind,
            DistrictKind::TransitPlaza
        );
    }

    #[test]
    fn city_coverage_heights_and_architectural_diversity() {
        let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
        let cells = all_cells(&bp);
        assert_eq!(cells.len(), 576);

        let mut district_cells: BTreeMap<DistrictId, usize> = BTreeMap::new();
        let mut combos: BTreeSet<(MassingArchetype, PodiumStyle, ShaftStyle, CrownStyle, String)> =
            BTreeSet::new();
        let mut ids: BTreeSet<u64> = BTreeSet::new();
        let mut district_heights: BTreeMap<DistrictId, (f32, f32, usize)> = BTreeMap::new();
        let mut total_buildings = 0usize;

        for cell in &cells {
            let plan = bp.generate_cell(*cell, CellLod::Near);
            *district_cells.entry(plan.dominant_district).or_insert(0) += 1;
            for b in &plan.buildings {
                assert!(ids.insert(b.building_id), "building ids must be unique");
                assert!(b.height_m.is_finite() && b.height_m > 0.0);
                assert!(b.albedo_tint.iter().all(|c| c.is_finite()));
                assert!(b.weathering.is_finite());
                assert!(b.emissive_dusk_offset_hr.is_finite());
                combos.insert((
                    b.massing,
                    b.podium,
                    b.shaft,
                    b.crown,
                    b.primary_material.clone(),
                ));
                let entry = district_heights.entry(b.district).or_insert((f32::INFINITY, 0.0, 0));
                entry.0 = entry.0.min(b.height_m);
                entry.1 = entry.1.max(b.height_m);
                entry.2 += 1;
                total_buildings += 1;
            }
        }

        assert_eq!(district_cells.len(), 7, "all 7 districts must own at least one cell");
        for (_, count) in &district_cells {
            assert!(*count > 0);
        }
        let corp = bp
            .districts
            .iter()
            .find(|d| d.kind == DistrictKind::CorpCore)
            .unwrap();
        let (_, corp_max, corp_count) = district_heights[&corp.id];
        assert!(corp_count > 0);
        assert!(corp_max >= 220.0, "CorpCore must reach supertall height, got {corp_max}");

        let neon = bp
            .districts
            .iter()
            .find(|d| d.kind == DistrictKind::NeonMarket)
            .unwrap();
        let (neon_min, neon_max, neon_count) = district_heights[&neon.id];
        assert!(neon_count > 0);
        assert!(
            neon_min >= 14.0 - 1.0e-3 && neon_max <= 52.0 + 1.0e-3,
            "NeonMarket heights must stay in 14..52 m, got {neon_min}..{neon_max}"
        );
        assert!(
            combos.len() >= 200,
            "expected 200+ unique (massing,podium,shaft,crown,material) combos, got {}",
            combos.len()
        );
        assert!(total_buildings > 500, "expected a dense city, got {total_buildings} buildings");
    }

    #[test]
    fn zero_buildings_intersect_roads_rails_or_canal() {
        let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
        let cells = all_cells(&bp);

        // Collect exclusion corridors with compatibility radius (building footprint circle).
        let mut corridors: Vec<(Vec2, Vec2, f32)> = Vec::new();
        for h in &bp.highways {
            let samples = h.sample_uniform(4.0);
            for w in samples.windows(2) {
                let width = 0.5 * (w[0].width_m + w[1].width_m);
                corridors.push((
                    Vec2::new(w[0].pos.x, w[0].pos.z),
                    Vec2::new(w[1].pos.x, w[1].pos.z),
                    width * 0.5,
                ));
            }
        }
        for r in &bp.rails {
            let samples = r.sample_uniform(4.0);
            for w in samples.windows(2) {
                corridors.push((
                    Vec2::new(w[0].pos.x, w[0].pos.z),
                    Vec2::new(w[1].pos.x, w[1].pos.z),
                    1.8,
                ));
            }
        }
        for water in &bp.waterways {
            let samples = water.sample_uniform(4.0);
            for w in samples.windows(2) {
                let width = 0.5 * (w[0].width_m + w[1].width_m);
                corridors.push((
                    Vec2::new(w[0].pos.x, w[0].pos.z),
                    Vec2::new(w[1].pos.x, w[1].pos.z),
                    width * 0.5,
                ));
            }
        }

        let mut checked = 0usize;
        for cell in &cells {
            let plan = bp.generate_cell(*cell, CellLod::Near);
            for b in &plan.buildings {
                let (hx, hz) = building_world_half_extents(b);
                let radius = (hx * hx + hz * hz).sqrt();
                let p = Vec2::new(b.center_xz[0], b.center_xz[1]);
                for &(a, b_end, half_w) in &corridors {
                    let d = point_segment_distance(p, a, b_end);
                    assert!(
                        d > radius + half_w - 0.5,
                        "building {:?} overlaps a road/rail/canal corridor: d={d}, radius={radius}, half_w={half_w}",
                        b.building_id
                    );
                }
                checked += 1;
                // Buildings also stay inside their own cell.
                let (min, max) = bp.cell_rect(*cell);
                assert!(b.center_xz[0] - hx >= min[0] - 1.0e-3);
                assert!(b.center_xz[0] + hx <= max[0] + 1.0e-3);
                assert!(b.center_xz[1] - hz >= min[1] - 1.0e-3);
                assert!(b.center_xz[1] + hz <= max[1] + 1.0e-3);
            }
        }
        assert!(checked > 500, "expected buildings to check, got {checked}");
    }

    #[test]
    fn exit_gantries_have_real_upcoming_district_labels() {
        let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
        let names: Vec<String> = bp.districts.iter().map(|d| d.name.to_uppercase()).collect();
        let mut gantry_count = 0usize;
        for cell in all_cells(&bp) {
            let plan = bp.generate_cell(cell, CellLod::Near);
            for s in &plan.sign_slots {
                if s.kind != SignSlotKind::HighwayExitGantry {
                    continue;
                }
                gantry_count += 1;
                assert!(
                    names.iter().any(|n| s.label_hint.starts_with(n.as_str())),
                    "gantry label {:?} does not name a real district",
                    s.label_hint
                );
                let parts: Vec<&str> = s.label_hint.split_whitespace().collect();
                assert!(parts.len() >= 3, "bad gantry label {:?}", s.label_hint);
                assert_eq!(parts[parts.len() - 1], "KM");
                let km: f32 = parts[parts.len() - 2].parse().expect("distance number");
                assert!(km > 0.0 && km < 3.0, "unreasonable gantry distance {km}");
            }
        }
        assert!(gantry_count > 0, "expected at least one HighwayExitGantry sign");
    }

    #[test]
    fn near_generation_is_fast_and_lod_filtering_is_monotonic() {
        let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
        let cells = all_cells(&bp);

        // Warm cache / branch predictor then time a batch of Near cells.
        let _ = bp.generate_cell(CellCoord::new(12, 12), CellLod::Near);
        let mut elapsed = 0.0f64;
        let mut max_ms = 0.0f64;
        for (i, cell) in cells.iter().enumerate() {
            let t = Instant::now();
            let _ = bp.generate_cell(*cell, CellLod::Near);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            elapsed += ms;
            max_ms = max_ms.max(ms);
            if i < 64 {
                // Keep the sample cheap; the full pass below still checks all cells.
            }
        }
        let avg_ms = elapsed / cells.len() as f64;
        let limit = if cfg!(debug_assertions) { 5.0 } else { 1.5 };
        assert!(
            avg_ms < limit,
            "average Near cell generation {avg_ms:.3} ms (max {max_ms:.3} ms) exceeded {limit} ms"
        );

        let mut near_objects = 0usize;
        let mut far_objects = 0usize;
        let mut mid_objects = 0usize;
        let mut tall_cell = None;
        for cell in &cells {
            let near = bp.generate_cell(*cell, CellLod::Near);
            let mid = bp.generate_cell(*cell, CellLod::Mid);
            let far = bp.generate_cell(*cell, CellLod::Far);
            near_objects += near.buildings.len()
                + near.road_chunks.len()
                + near.rail_chunks.len()
                + near.bridges.len()
                + near.prop_slots.len()
                + near.sign_slots.len();
            mid_objects += mid.buildings.len()
                + mid.road_chunks.len()
                + mid.rail_chunks.len()
                + mid.bridges.len()
                + mid.prop_slots.len()
                + mid.sign_slots.len();
            far_objects += far.buildings.len()
                + far.road_chunks.len()
                + far.rail_chunks.len()
                + far.bridges.len()
                + far.prop_slots.len()
                + far.sign_slots.len();

            assert!(far.prop_slots.is_empty() && far.sign_slots.is_empty());
            assert!(far.road_chunks.is_empty() && far.rail_chunks.is_empty() && far.bridges.is_empty());
            assert!(far.buildings.iter().all(|b| b.height_m >= 38.0));
            assert!(mid.prop_slots.is_empty() && mid.sign_slots.is_empty());
            assert!(mid
                .road_chunks
                .iter()
                .all(|c| c.tier.is_major() || c.is_rail));
            // Mid/Near building identities must match.
            let near_map: BTreeMap<u64, &ParcelBuilding> =
                near.buildings.iter().map(|b| (b.building_id, b)).collect();
            for b in &mid.buildings {
                assert_eq!(near_map.get(&b.building_id), Some(&b));
            }
            for b in &far.buildings {
                assert_eq!(near_map.get(&b.building_id), Some(&b));
            }
            if near.buildings.iter().any(|b| b.height_m >= 60.0) {
                tall_cell = Some((*cell, near));
            }
        }
        assert!(near_objects > mid_objects);
        assert!(near_objects > far_objects * 4, "Far must be much cheaper than Near");
        assert!(far_objects > 0);
        let (_, tall_near) = tall_cell.expect("expected a cell with tall buildings");
        let tall_far = bp.generate_cell(
            bp.cell_for_world_xz(tall_near.buildings[0].center_xz[0], tall_near.buildings[0].center_xz[1])
                .unwrap(),
            CellLod::Far,
        );
        assert!(!tall_far.buildings.is_empty());
    }

    #[test]
    fn time_of_day_schedule_is_continuous_and_wraps() {
        let midnight = evaluate_city_time_of_day(0.0);
        let wrapped = evaluate_city_time_of_day(24.0);
        assert_eq!(midnight, wrapped, "0:00 and 24:00 must match exactly");
        let noon = evaluate_city_time_of_day(12.0);
        let just_before = evaluate_city_time_of_day(23.999);
        let just_after = evaluate_city_time_of_day(0.001);
        assert!((just_before.streetlamp_intensity - just_after.streetlamp_intensity).abs() < 0.01);
        assert!((just_before.sun_elevation_rad - just_after.sun_elevation_rad).abs() < 0.01);
        assert!((just_before.traffic_density_scale - just_after.traffic_density_scale).abs() < 0.01);

        // Noon: crisp ambient, lamps off, neon dimmed, low window occupancy.
        assert!(noon.streetlamp_intensity <= 0.01, "lamps off at noon: {}", noon.streetlamp_intensity);
        assert!((noon.sign_emissive_scale - 0.22).abs() < 0.02);
        assert!(noon.volumetric_ambient_scale > 0.8);
        assert!(noon.window_lit_fraction < 0.2);
        assert!(noon.sun_elevation_rad > 1.0);

        // Midnight: full lamps/neon, dark ambient, sparse traffic, negative sun.
        assert!(midnight.streetlamp_intensity >= 0.99);
        assert!(midnight.sign_emissive_scale >= 0.99);
        assert!(midnight.volumetric_ambient_scale <= 0.15, "ambient {}", midnight.volumetric_ambient_scale);
        assert!((midnight.traffic_density_scale - 0.38).abs() < 0.03);
        assert!(midnight.sun_elevation_rad < -0.9);
        assert!(midnight.window_lit_fraction < 0.6);

        // Dusk golden peak around 17:30, rush-hour traffic, evening window peak.
        let dusk = evaluate_city_time_of_day(17.5);
        assert!(dusk.lut_golden_dusk_weight > 0.95, "golden dusk {}", dusk.lut_golden_dusk_weight);
        assert!(dusk.traffic_density_scale > 1.2, "dusk traffic {}", dusk.traffic_density_scale);
        let mut max_golden = 0.0f32;
        let mut max_hour = 0.0f32;
        for i in 0..(24 * 60) {
            let h = i as f32 / 60.0;
            let w = evaluate_city_time_of_day(h).lut_golden_dusk_weight;
            if w > max_golden {
                max_golden = w;
                max_hour = h;
            }
        }
        assert!((max_hour - 17.5).abs() < 0.15, "golden peak at {max_hour}");
        let evening = evaluate_city_time_of_day(20.5);
        assert!(evening.window_lit_fraction > 0.6);
        assert!(evening.window_lit_fraction > noon.window_lit_fraction + 0.4);
        assert!(midnight.lut_cyber_noir_weight > 0.9);
        assert!(noon.lut_cyber_noir_weight < 0.05);
        assert!(dusk.sky_horizon_intensity > noon.sky_horizon_intensity);
        assert!(evaluate_city_time_of_day(f32::NAN).sun_elevation_rad.is_finite());
        assert_eq!(evaluate_city_time_of_day(f32::NAN), noon);
    }

    #[test]
    fn internal_road_network_is_dense_and_connected() {
        let bp = CityBlueprint::cyberpunk_metropolis_3km(42);
        let graph = bp.road_graph();
        assert!(
            graph.total_road_km >= 45.0,
            "expected >= 45 km of drivable roads, got {:.2} km",
            graph.total_road_km
        );
        assert!(
            graph.intersection_count() >= 120,
            "expected >= 120 real intersections, got {}",
            graph.intersection_count()
        );
        assert!(graph.edges.len() > 1000, "expected a dense road graph, got {} edges", graph.edges.len());
        assert!(graph.nodes.iter().any(|n| n.is_roundabout), "Transit Plaza roundabout node missing");
        assert!(graph.edges.iter().any(|e| e.tier == RoadTier::ServiceAlley), "drivable service alleys missing");
        assert!(graph.edges.iter().any(|e| e.tier == RoadTier::ElevatedSkyway), "elevated skyway edges missing");
        assert!(graph.edges.iter().any(|e| e.tier == RoadTier::RingExpressway), "ring expressway edges missing");
        assert!(graph.nodes.iter().any(|n| n.is_signalized), "signalized intersections missing");
        let mut edge_ids: BTreeSet<u32> = BTreeSet::new();
        for e in &graph.edges {
            assert!(edge_ids.insert(e.id));
            assert!(e.length_m.is_finite() && e.length_m > 0.0);
            assert!(e.width_m.is_finite() && e.width_m > 0.0);
            assert!(e.speed_limit_kmh.is_finite() && e.speed_limit_kmh > 0.0);
            assert!(e.waypoints.iter().all(|w| w.is_finite()));
            assert!(graph.nodes.get(e.from as usize).map_or(false, |n| n.connected_edges.contains(&e.id)));
            assert!(graph.nodes.get(e.to as usize).map_or(false, |n| n.connected_edges.contains(&e.id)));
        }
        // All seven districts own internal street edges.
        let mut districts_with_edges: BTreeSet<DistrictId> = BTreeSet::new();
        for e in &graph.edges {
            if let Some(n) = graph.nodes.get(e.from as usize) {
                districts_with_edges.insert(n.district);
            }
        }
        assert_eq!(districts_with_edges.len(), 7, "all 7 districts must have drivable edges");
        // The network is dominated by one connected drivable component (ramps tie highways to surface streets).
        let mut adj: Vec<Vec<u32>> = vec![Vec::new(); graph.nodes.len()];
        for e in &graph.edges {
            adj[e.from as usize].push(e.to);
            adj[e.to as usize].push(e.from);
        }
        let mut visited = vec![false; graph.nodes.len()];
        let start = graph
            .nodes
            .iter()
            .position(|n| n.connected_edges.len() >= 3)
            .expect("an intersection");
        let mut stack = vec![start];
        visited[start] = true;
        let mut reach = 0usize;
        while let Some(v) = stack.pop() {
            reach += 1;
            for &u in &adj[v] {
                if !visited[u as usize] {
                    visited[u as usize] = true;
                    stack.push(u as usize);
                }
            }
        }
        assert!(
            reach * 100 / graph.nodes.len() >= 92,
            "largest road component covers {reach}/{} nodes",
            graph.nodes.len()
        );
        // Internal streets also avoid building footprints.
        let mut corridors: Vec<(Vec2, Vec2, f32)> = Vec::new();
        for st in &bp.streets {
            let samples = st.sample_uniform(4.0);
            for w in samples.windows(2) {
                corridors.push((
                    Vec2::new(w[0].pos.x, w[0].pos.z),
                    Vec2::new(w[1].pos.x, w[1].pos.z),
                    0.25 * (w[0].width_m + w[1].width_m),
                ));
            }
        }
        for cell in all_cells(&bp) {
            let plan = bp.generate_cell(cell, CellLod::Near);
            for b in &plan.buildings {
                let hx = b.size_xz[0] * 0.5;
                let hz = b.size_xz[1] * 0.5;
                for &(a, c, half_w) in &corridors {
                    assert!(
                        !segment_hits_oriented_box(a, c, b.center_xz[0], b.center_xz[1], hx, hz, b.yaw, half_w - 0.05),
                        "building {:?} overlaps internal street corridor {a:?}->{c:?} half_w {half_w}",
                        b.building_id
                    );
                }
            }
        }
    }

    #[test]
    fn generic_blueprint_handles_bad_data_without_panicking() {
        let bp = CityBlueprint::new(
            7,
            "Tiny",
            f32::NAN,
            -5.0,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let plan = bp.generate_cell(CellCoord::new(0, 0), CellLod::Near);
        assert_eq!(plan.dominant_district, DistrictId(0));
        assert!(plan.buildings.iter().all(|b| b.height_m.is_finite()));
        assert!(plan.prop_slots.iter().all(|p| p.pos.is_finite()));
        assert_eq!(bp.generate_cell(CellCoord::new(-50, 99), CellLod::Far).buildings.len(), 0);

        // Degenerate highway / rail / waterway splines do not panic.
        let h = HighwaySpline {
            id: 1,
            name: "empty".into(),
            tier: RoadTier::LocalStreet,
            lanes_per_dir: 1,
            closed_loop: false,
            elevated_clearance_m: 0.0,
            waypoints: Vec::new(),
        };
        let s = h.sample(f32::NAN);
        assert!(s.pos.is_finite());
        assert!(h.sample_uniform(0.0).is_empty());
        assert!(h.pillar_positions().is_empty());

        let rail = RailSpline {
            id: 1,
            name: "r".into(),
            closed_loop: true,
            accent_color: [1.0, 1.0, 1.0],
            waypoints: vec![Vec3::ZERO],
            station_ts: vec![(f32::NAN, "nowhere".into())],
        };
        assert!(rail.sample_uniform(5.0).len() <= 1);
        assert_eq!(rail.station_positions().len(), 1);

        let water = WaterwaySpline {
            id: 1,
            name: "w".into(),
            water_y: 0.0,
            waypoints: vec![(Vec3::ZERO, f32::NAN)],
        };
        assert!(water.sample(f32::INFINITY).0.is_finite());
        let _ = water.detect_crossings(&[h], &[rail]);
    }

}
