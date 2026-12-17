//! Universal architecture and site blueprint schema.
//!
//! These are pure data structures: the geometry engine in `facade`, `building`, `props` and
//! `city` never checks for a named theme. Every architectural decision is driven by the fields
//! below, so a sci-fi megacity, a gothic citadel or a ruined arena all run through the same code.

use crate::texgen::graph::MaterialBlueprint;

/// Index into the site's `material_palette`. Theme-agnostic role handle for kit meshes and
/// unique meshes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MatSlot(pub u16);

impl MatSlot {
    pub const fn new(index: u16) -> Self {
        Self(index)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Footprint silhouette of one massing tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FootprintShape {
    Rect,
    ChamferedOctagon,
    LShape,
    Cross,
    SteppedTower,
}

/// One vertical massing tier. `footprint_scale` is relative to a 10 m canonical base footprint.
#[derive(Clone, Debug, PartialEq)]
pub struct MassingTier {
    pub footprint_scale: [f32; 2],
    pub height_m: f32,
    pub stories: u32,
    /// 0 = straight walls, higher values pull the tier top inward.
    pub taper: f32,
    /// Upper tiers may overhang the tier below by this many metres.
    pub cantilever_m: f32,
    pub shape: FootprintShape,
}

/// Window / bay aperture vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ApertureKind {
    RecessedRectWindow,
    CurtainGlassBay,
    PointedGothicArch,
    RoseWindow,
    IndustrialVent,
    NeonSignBay,
    ArcadeColonnade,
}

/// Facade rhythm and aperture rule for ground or upper stories.
#[derive(Clone, Debug, PartialEq)]
pub struct FacadeRule {
    pub bay_width_m: f32,
    pub story_height_m: f32,
    pub pier_width_m: f32,
    pub pier_depth_m: f32,
    pub aperture: ApertureKind,
    pub window_recess_m: f32,
    pub mullion_cols: u8,
    pub mullion_rows: u8,
    pub cornice_height_m: f32,
    pub cornice_outset_m: f32,
    pub balcony_every_n_floors: u8,
    pub buttress_depth_m: f32,
    pub pipe_conduit_density: f32,
    /// Exposed half-timber beam framing on the facade (medieval jettied townhouses).
    pub timber_framing: bool,
    pub neon_trim_color: Option<[f32; 3]>,
    /// Depth of protruding full-height vertical structural fins / corner mega-columns (m).
    pub fin_depth_m: f32,
    /// Depth of protruding horizontal floor spandrel slab ledges at every story (m).
    pub spandrel_depth_m: f32,
    /// Insert a deeply recessed mechanical sky-lobby / louver floor every N floors (0 = none).
    pub sky_lobby_every_n_floors: u8,
    /// External diagonal steel X-bracing exoskeleton across facade bays.
    pub x_bracing: bool,
    /// Deeply recessed apartment balconies with metal railings (0.0 = none, e.g. 0.75 m).
    pub recessed_balcony_depth_m: f32,
    /// Density of 3D wall-mounted AC compressor units (0.0..1.0).
    pub ac_unit_density: f32,
    /// External steel fire-escape stair landings and diagonal flights on streetfront facades.
    pub fire_escape: bool,
    /// Glass-fronted external elevator shaft with illuminated cab on primary tower face.
    pub external_elevator: bool,
    /// Optional recessed interior lit-window slot for selective 15-20% illuminated rooms.
    pub lit_window_mat: Option<MatSlot>,
    /// Edge chamfer/bevel width in metres applied to structural corners, piers,
    /// cornices and frames. 0 disables beveling (cheapest geometry).
    pub bevel_m: f32,
    pub wall_mat: MatSlot,
    pub trim_mat: MatSlot,
    pub window_mat: MatSlot,
    pub accent_mat: MatSlot,
}

/// Roof silhouette rule.
#[derive(Clone, Debug, PartialEq)]
pub enum RoofRule {
    FlatParapet,
    PitchedGable {
        pitch_m: f32,
    },
    GothicSpire {
        spire_height_m: f32,
        pinnacles: bool,
    },
    SteppedCrown {
        tiers: u8,
    },
    Dome {
        height_m: f32,
    },
    RooftopMechanical {
        antennas: u32,
        cooling_towers: u32,
        helipad: bool,
    },
    /// Slanted corporate skyscraper crown with optional twin communication spires and helipad.
    AngledCrown {
        slant_height_m: f32,
        twin_spires: bool,
        helipad: bool,
    },
    CrenellatedBattlement,
}

/// Complete theme-agnostic building archetype.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchitectureBlueprint {
    pub name: String,
    pub tiers: Vec<MassingTier>,
    pub ground_facade: FacadeRule,
    pub upper_facade: FacadeRule,
    pub roof: RoofRule,
    pub enterable_ground_floor: bool,
    pub door_width_m: f32,
    pub door_height_m: f32,
    pub seed: u64,
}

/// District zoning rule indexed by normalized radial distance from the city centre.
#[derive(Clone, Debug, PartialEq)]
pub struct DistrictRule {
    pub name: String,
    pub radial_range: [f32; 2],
    pub density: f32,
    pub height_scale: [f32; 2],
    pub building_archetypes: Vec<usize>,
    pub elevated_walkway_chance: f32,
    pub street_prop_density: f32,
    pub light_color: [f32; 3],
    pub light_intensity: f32,
    pub light_spacing_m: f32,
}

/// Street network topology family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreetTopology {
    GridWithDiagonals,
    ConcentricTerracedCitadel,
    OrganicRadial,
    MultiLevelBoulevard,
}

/// Perimeter wall / barrier style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PerimeterStyle {
    StoneCurtainWall,
    IndustrialBarrier,
}

/// Curtain wall, bastions, gatehouses or an industrial sea-wall barrier.
#[derive(Clone, Debug, PartialEq)]
pub struct PerimeterWallRule {
    pub style: PerimeterStyle,
    pub height_m: f32,
    pub thickness_m: f32,
    pub bastion_spacing_m: f32,
    pub bastion_radius_m: f32,
    pub bastion_height_m: f32,
    pub gate_width_m: f32,
    pub gate_height_m: f32,
    pub crenellated: bool,
    pub material: MatSlot,
    pub trim_material: MatSlot,
}

/// Architectural style of the hero landmark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LandmarkStyle {
    /// Generic blueprint archetype placed on a podium.
    Generic,
    /// True cruciform Gothic cathedral: nave, transepts, apse, rose window, twin towers, spire.
    CruciformCathedral,
    /// Tiered corporate citadel megatower.
    CorporateCitadel,
}

/// Central hero landmark rule (megatower podium or elevated cathedral).
#[derive(Clone, Debug, PartialEq)]
pub struct LandmarkRule {
    pub style: LandmarkStyle,
    pub name: String,
    pub archetype_index: usize,
    pub footprint_m: [f32; 2],
    pub height_m: f32,
    pub podium_radius_m: f32,
    pub grand_steps: u32,
    pub step_width_m: f32,
    pub flying_buttresses: bool,
    pub beacon_spire_m: f32,
    pub beacon_color: [f32; 3],
    pub light_intensity: f32,
    pub material: MatSlot,
    pub trim_material: MatSlot,
}

/// Elevated skybridge / monorail / stone viaduct rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BridgeKind {
    Skybridge,
    StoneViaduct,
    /// Continuous elevated highway / monorail deck on grounded T-piers down an avenue median.
    HighwayViaduct,
}

/// Explicit embellishment plaza carved out of the street grid (in addition to the landmark plaza).
#[derive(Clone, Debug, PartialEq)]
pub struct PlazaRule {
    pub center: [f32; 2],
    pub radius_m: f32,
    /// Fontains / market dressing come from `StreetFurnitureRule`; this marks the plaza's use.
    pub market: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ElevatedBridgeRule {
    pub kind: BridgeKind,
    pub heights_m: Vec<f32>,
    pub span_m: f32,
    pub width_m: f32,
    pub deck_thickness_m: f32,
    pub arch_radius_m: f32,
    pub density: f32,
    pub material: MatSlot,
    pub trim_material: MatSlot,
    pub accent_material: MatSlot,
    pub light_spacing_m: f32,
    pub light_color: [f32; 3],
    pub light_intensity: f32,
}

/// Street furniture density and feature switches.
#[derive(Clone, Debug, PartialEq)]
pub struct StreetFurnitureRule {
    pub bollards: bool,
    pub grates: bool,
    pub benches: bool,
    pub market_stalls: bool,
    pub kiosks: bool,
    pub lanterns: bool,
    pub neon_pylons: bool,
    pub braziers: bool,
    pub banners: bool,
    pub overhead_cables: bool,
    pub stone_arches: bool,
    pub fountains: bool,
    pub green_strips: bool,
    /// Parked angular cyber vehicles along curb lanes.
    pub cyber_vehicles: bool,
    /// Illuminated sidewalk vending machines.
    pub vending_machines: bool,
    /// Projecting vertical neon sign blades on building facades.
    pub neon_signs: bool,
    /// Rooftop holographic billboards on dark steel truss frames.
    pub holo_billboards: bool,
    /// Wooden market carts and barrel/crate stacks.
    pub market_carts: bool,
    pub density: f32,
    pub metal_mat: MatSlot,
    pub wood_mat: MatSlot,
    pub fabric_mat: MatSlot,
    /// Secondary cloth colour for two-tone awnings / alt stalls.
    pub fabric_accent_mat: MatSlot,
    /// Alternate cloth colour for a second stall variant.
    pub fabric_alt_mat: MatSlot,
    /// Glazing slot (vehicle canopies, lantern glass, etc.).
    pub glass_mat: MatSlot,
    pub emissive_mat: MatSlot,
    pub stone_mat: MatSlot,
    pub water_mat: MatSlot,
}

/// Dedicated circular arena rule (used by the 100 m ruined sanctuary arena).
#[derive(Clone, Debug, PartialEq)]
pub struct ArenaRule {
    /// Flat combat floor radius in metres (the clear fight ring is smaller by the cover margin).
    pub floor_radius_m: f32,
    /// Ruined colonnade / arch ring radius.
    pub arch_radius_m: f32,
    /// Outer broken perimeter ring radius.
    pub perimeter_radius_m: f32,
    pub brazier_count: u32,
    pub broken_arches: u32,
    pub banner_count: u32,
    pub watchtower_offset_m: [f32; 2],
    pub watchtower_height_m: f32,
    pub floor_mat: MatSlot,
    pub wall_mat: MatSlot,
    pub trim_mat: MatSlot,
    pub emissive_mat: MatSlot,
}

/// Universal site blueprint: can describe any 100 m arena or full 500 m × 500 m city.
#[derive(Clone, Debug, PartialEq)]
pub struct SiteBlueprint {
    pub name: String,
    pub extent_m: f32,
    pub seed: u64,
    pub topology: StreetTopology,
    pub arterial_width_m: f32,
    pub secondary_width_m: f32,
    pub alley_width_m: f32,
    pub curb_height_m: f32,
    pub sidewalk_width_m: f32,
    pub road_mat: MatSlot,
    pub sidewalk_mat: MatSlot,
    pub plaza_mat: MatSlot,
    /// White dashed lane-paint slot.
    pub lane_mark_mat: MatSlot,
    /// Yellow double-centreline paint slot.
    pub center_mark_mat: MatSlot,
    pub districts: Vec<DistrictRule>,
    pub archetypes: Vec<ArchitectureBlueprint>,
    pub perimeter_wall: Option<PerimeterWallRule>,
    pub hero_landmark: LandmarkRule,
    pub elevated_bridges: Option<ElevatedBridgeRule>,
    /// Grounded highway / monorail viaducts running along main avenues (optional).
    pub highway_viaducts: Option<ElevatedBridgeRule>,
    /// Extra carved public squares (beyond the landmark plaza).
    pub plazas: Vec<PlazaRule>,
    pub street_furniture: StreetFurnitureRule,
    pub arena: Option<ArenaRule>,
    /// Material palette indexed by `MatSlot`.
    pub material_palette: Vec<MaterialBlueprint>,
}
