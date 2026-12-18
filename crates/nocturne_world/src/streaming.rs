//! Generic progressive world streaming: deterministic LOD cell scheduling with hysteresis,
//! velocity lookahead and per-tick load/unload budgets.
//!
//! This module is intentionally game-agnostic and depends only on `glam` and the standard
//! library. A game owns cell content generation (terrain, city plans, props) and calls
//! [`WorldStreamer::update`] once per tick with the player/camera focus position and velocity;
//! the returned [`StreamingEvent`] list is the deterministic work queue for that tick.

use glam::{Vec2, Vec3};
use std::collections::BTreeMap;

/// Integer cell coordinate in the streaming grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellCoord {
    pub x: i32,
    pub z: i32,
}

impl CellCoord {
    /// Construct a cell coordinate from grid indices.
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }
}

/// Cell level-of-detail, ordered from coarsest (`Unloaded`) to finest (`Near`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StreamLod {
    /// Cell has no resident content.
    #[default]
    Unloaded,
    /// Skyline / macro representation only (typically thousands of metres away).
    Far,
    /// Major roads, structures and medium-detail content.
    Mid,
    /// Full detail: props, signs, local streets and decorations.
    Near,
}

impl StreamLod {
    /// Whether this LOD represents loaded content.
    pub const fn is_loaded(self) -> bool {
        !matches!(self, StreamLod::Unloaded)
    }

    /// Stable lower-case name for diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            StreamLod::Unloaded => "unloaded",
            StreamLod::Far => "far",
            StreamLod::Mid => "mid",
            StreamLod::Near => "near",
        }
    }
}

/// Tunable streaming configuration. All radii are measured in metres in the XZ plane from the
/// velocity-shifted streaming focus to cell centres.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamingConfig {
    /// Square cell edge length in metres.
    pub cell_size_m: f32,
    /// Cells whose centre is within this radius receive `Near` detail.
    pub near_radius_m: f32,
    /// Cells whose centre is within this radius receive at least `Mid` detail.
    pub mid_radius_m: f32,
    /// Cells whose centre is within this radius receive `Far` detail.
    pub far_radius_m: f32,
    /// Hysteresis band in metres applied to every LOD transition to prevent boundary thrashing.
    pub hysteresis_m: f32,
    /// How many seconds of vehicle travel to look ahead when shifting the streaming focus.
    pub lookahead_seconds: f32,
    /// Maximum distance in metres the streaming focus may lead the actual focus position.
    pub max_lookahead_m: f32,
    /// Maximum number of `Load` + `Upgrade` events emitted per tick.
    pub max_loads_per_tick: usize,
    /// Maximum number of `Unload` + `Downgrade` events emitted per tick.
    pub max_unloads_per_tick: usize,
    /// Optional inclusive finite cell map bounds, e.g. `(CellCoord::new(0, 0), CellCoord::new(23, 23))`.
    pub world_bounds_cells: Option<(CellCoord, CellCoord)>,
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            cell_size_m: 125.0,
            near_radius_m: 220.0,
            mid_radius_m: 650.0,
            far_radius_m: 2500.0,
            hysteresis_m: 24.0,
            lookahead_seconds: 1.6,
            max_lookahead_m: 120.0,
            max_loads_per_tick: 6,
            max_unloads_per_tick: 8,
            world_bounds_cells: None,
        }
    }
}

impl StreamingConfig {
    /// Return a copy with non-finite, negative or degenerate values clamped to safe defaults.
    pub fn sanitized(&self) -> Self {
        let cell_size_m = sanitize_positive(self.cell_size_m, 125.0, 1.0, 100_000.0);
        let near = sanitize_nonneg(self.near_radius_m, 220.0, 1.0e7);
        let mid = sanitize_nonneg(self.mid_radius_m, 650.0, 1.0e7).max(near);
        let far = sanitize_nonneg(self.far_radius_m, 2500.0, 1.0e7).max(mid);
        let h = sanitize_nonneg(self.hysteresis_m, 24.0, far * 0.5);
        let lookahead_seconds = sanitize_nonneg(self.lookahead_seconds, 1.6, 60.0);
        let max_lookahead_m = sanitize_nonneg(self.max_lookahead_m, 120.0, 1.0e5);
        let world_bounds_cells = self.world_bounds_cells.map(|(a, b)| {
            (
                CellCoord::new(a.x.min(b.x), a.z.min(b.z)),
                CellCoord::new(a.x.max(b.x), a.z.max(b.z)),
            )
        });
        Self {
            cell_size_m,
            near_radius_m: near,
            mid_radius_m: mid,
            far_radius_m: far,
            hysteresis_m: h,
            lookahead_seconds,
            max_lookahead_m,
            max_loads_per_tick: self.max_loads_per_tick,
            max_unloads_per_tick: self.max_unloads_per_tick,
            world_bounds_cells,
        }
    }
}

/// One deterministic streaming transition emitted by [`WorldStreamer::update`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamingEvent {
    /// A previously unloaded cell begins streaming at `lod`.
    Load { cell: CellCoord, lod: StreamLod },
    /// A loaded cell gains finer detail.
    Upgrade {
        cell: CellCoord,
        from: StreamLod,
        to: StreamLod,
    },
    /// A loaded cell drops to coarser detail without unloading.
    Downgrade {
        cell: CellCoord,
        from: StreamLod,
        to: StreamLod,
    },
    /// A loaded cell is evicted completely.
    Unload { cell: CellCoord, from: StreamLod },
}

/// Snapshot of streamer occupancy and outstanding work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamingStats {
    pub near: usize,
    pub mid: usize,
    pub far: usize,
    /// Finer-LOD transitions (loads and upgrades) still waiting for budget after the last update.
    pub pending_upgrades: usize,
    pub total_loaded: usize,
}

#[derive(Clone, Copy, Debug)]
struct Transition {
    cell: CellCoord,
    from: StreamLod,
    to: StreamLod,
    dist: f32,
}

/// Deterministic progressive cell streamer with three LOD rings, hysteresis, lookahead and
/// per-tick transition budgets.
#[derive(Clone, Debug)]
pub struct WorldStreamer {
    config: StreamingConfig,
    cells: BTreeMap<CellCoord, StreamLod>,
    pending_upgrades: usize,
}

impl WorldStreamer {
    /// Create a streamer from `config`, sanitising invalid values.
    pub fn new(config: StreamingConfig) -> Self {
        Self {
            config: config.sanitized(),
            cells: BTreeMap::new(),
            pending_upgrades: 0,
        }
    }

    /// The sanitised configuration in use.
    pub fn config(&self) -> &StreamingConfig {
        &self.config
    }

    /// Grid cell containing a world position. Non-finite coordinates map to the origin cell and
    /// extreme coordinates saturate to `i32` bounds instead of overflowing.
    pub fn cell_for_pos(&self, pos: Vec3) -> CellCoord {
        let cs = self.config.cell_size_m as f64;
        CellCoord::new(axis_to_cell(pos.x, cs), axis_to_cell(pos.z, cs))
    }

    /// World-space centre of a cell at `y = 0`.
    pub fn cell_center(&self, cell: CellCoord) -> Vec3 {
        let cs = self.config.cell_size_m as f64;
        let x = (cell.x as f64 + 0.5) * cs;
        let z = (cell.z as f64 + 0.5) * cs;
        Vec3::new(x as f32, 0.0, z as f32)
    }

    /// Current LOD of `cell` (`Unloaded` when absent).
    pub fn cell_lod(&self, cell: CellCoord) -> StreamLod {
        self.cells.get(&cell).copied().unwrap_or(StreamLod::Unloaded)
    }

    /// Advance streaming around `focus_pos` with velocity `velocity_mps`.
    ///
    /// Emits upgrades/loads ordered closest (and forward-biased via lookahead) first, followed by
    /// downgrades/unloads ordered farthest first. At most `max_loads_per_tick` load/upgrade events
    /// and `max_unloads_per_tick` downgrade/unload events are applied per call.
    pub fn update(&mut self, focus_pos: Vec3, velocity_mps: Vec3) -> Vec<StreamingEvent> {
        let cfg = &self.config;
        let focus = sanitize_vec3(focus_pos);
        let vel = sanitize_vec3(velocity_mps);

        let mut look = vel * cfg.lookahead_seconds;
        let len = look.length();
        if cfg.max_lookahead_m <= 0.0 || !len.is_finite() || len <= 1.0e-6 {
            look = Vec3::ZERO;
        } else if len > cfg.max_lookahead_m {
            look *= cfg.max_lookahead_m / len;
        }
        let stream_focus = focus + look;

        let mut upgrades: Vec<Transition> = Vec::new();
        let mut downgrades: Vec<Transition> = Vec::new();

        // Evaluate already-loaded cells against hysteresis-adjusted thresholds.
        for (&cell, &cur) in &self.cells {
            let d = self.distance_to_focus(cell, stream_focus);
            let target = target_for_loaded(cur, d, cfg);
            if target > cur {
                upgrades.push(Transition {
                    cell,
                    from: cur,
                    to: target,
                    dist: d,
                });
            } else if target < cur {
                downgrades.push(Transition {
                    cell,
                    from: cur,
                    to: target,
                    dist: d,
                });
            }
        }

        // Scan candidate cells around the forward-shifted focus.
        let scan_radius_cells = ((cfg.far_radius_m as f64 / cfg.cell_size_m as f64).ceil() as i64)
            .clamp(0, 512)
            + 1;
        let focus_cell = self.cell_for_pos(stream_focus);
        let focus_x = focus_cell.x as i64;
        let focus_z = focus_cell.z as i64;
        let mut lo_x = (focus_x - scan_radius_cells).max(i32::MIN as i64);
        let mut hi_x = (focus_x + scan_radius_cells).min(i32::MAX as i64);
        let mut lo_z = (focus_z - scan_radius_cells).max(i32::MIN as i64);
        let mut hi_z = (focus_z + scan_radius_cells).min(i32::MAX as i64);
        if let Some((min_b, max_b)) = cfg.world_bounds_cells {
            lo_x = lo_x.max(min_b.x as i64);
            hi_x = hi_x.min(max_b.x as i64);
            lo_z = lo_z.max(min_b.z as i64);
            hi_z = hi_z.min(max_b.z as i64);
        }
        if lo_x <= hi_x && lo_z <= hi_z {
            for cz in lo_z..=hi_z {
                for cx in lo_x..=hi_x {
                    let cell = CellCoord::new(cx as i32, cz as i32);
                    if self.cells.contains_key(&cell) {
                        continue;
                    }
                    let d = self.distance_to_focus(cell, stream_focus);
                    if d <= cfg.far_radius_m {
                        let lod = if d <= cfg.near_radius_m {
                            StreamLod::Near
                        } else if d <= cfg.mid_radius_m {
                            StreamLod::Mid
                        } else {
                            StreamLod::Far
                        };
                        upgrades.push(Transition {
                            cell,
                            from: StreamLod::Unloaded,
                            to: lod,
                            dist: d,
                        });
                    }
                }
            }
        }

        upgrades.sort_by(|a, b| {
            a.dist
                .total_cmp(&b.dist)
                .then_with(|| a.cell.cmp(&b.cell))
        });
        downgrades.sort_by(|a, b| {
            b.dist
                .total_cmp(&a.dist)
                .then_with(|| a.cell.cmp(&b.cell))
        });

        let mut events = Vec::new();
        let mut applied_loads = 0usize;
        let mut pending_upgrades = 0usize;
        for t in upgrades {
            if applied_loads < cfg.max_loads_per_tick {
                self.cells.insert(t.cell, t.to);
                if t.from == StreamLod::Unloaded {
                    events.push(StreamingEvent::Load {
                        cell: t.cell,
                        lod: t.to,
                    });
                } else {
                    events.push(StreamingEvent::Upgrade {
                        cell: t.cell,
                        from: t.from,
                        to: t.to,
                    });
                }
                applied_loads += 1;
            } else {
                pending_upgrades += 1;
            }
        }

        let mut applied_unloads = 0usize;
        for t in downgrades {
            if applied_unloads >= cfg.max_unloads_per_tick {
                break;
            }
            if t.to == StreamLod::Unloaded {
                self.cells.remove(&t.cell);
                events.push(StreamingEvent::Unload {
                    cell: t.cell,
                    from: t.from,
                });
            } else {
                self.cells.insert(t.cell, t.to);
                events.push(StreamingEvent::Downgrade {
                    cell: t.cell,
                    from: t.from,
                    to: t.to,
                });
            }
            applied_unloads += 1;
        }

        self.pending_upgrades = pending_upgrades;
        events
    }

    /// Summary of currently loaded cells and pending finer-LOD work.
    pub fn stats(&self) -> StreamingStats {
        let mut s = StreamingStats {
            pending_upgrades: self.pending_upgrades,
            total_loaded: self.cells.len(),
            ..StreamingStats::default()
        };
        for lod in self.cells.values() {
            match lod {
                StreamLod::Near => s.near += 1,
                StreamLod::Mid => s.mid += 1,
                StreamLod::Far => s.far += 1,
                StreamLod::Unloaded => {}
            }
        }
        s
    }

    /// All loaded cells with their LOD in deterministic ascending [`CellCoord`] order.
    pub fn loaded_cells(&self) -> impl Iterator<Item = (CellCoord, StreamLod)> + '_ {
        self.cells.iter().map(|(&cell, &lod)| (cell, lod))
    }

    fn distance_to_focus(&self, cell: CellCoord, focus: Vec3) -> f32 {
        let center = self.cell_center(cell);
        let dx = center.x - focus.x;
        let dz = center.z - focus.z;
        let d = Vec2::new(dx, dz).length();
        if d.is_finite() {
            d
        } else {
            f32::INFINITY
        }
    }
}

fn target_for_loaded(cur: StreamLod, d: f32, cfg: &StreamingConfig) -> StreamLod {
    let h = cfg.hysteresis_m;
    match cur {
        StreamLod::Near => {
            if d <= cfg.near_radius_m + h {
                StreamLod::Near
            } else if d <= cfg.mid_radius_m + h {
                StreamLod::Mid
            } else if d <= cfg.far_radius_m + h {
                StreamLod::Far
            } else {
                StreamLod::Unloaded
            }
        }
        StreamLod::Mid => {
            if d <= cfg.near_radius_m - h {
                StreamLod::Near
            } else if d <= cfg.mid_radius_m + h {
                StreamLod::Mid
            } else if d <= cfg.far_radius_m + h {
                StreamLod::Far
            } else {
                StreamLod::Unloaded
            }
        }
        StreamLod::Far => {
            if d <= cfg.near_radius_m - h {
                StreamLod::Near
            } else if d <= cfg.mid_radius_m - h {
                StreamLod::Mid
            } else if d <= cfg.far_radius_m + h {
                StreamLod::Far
            } else {
                StreamLod::Unloaded
            }
        }
        StreamLod::Unloaded => StreamLod::Unloaded,
    }
}

fn axis_to_cell(v: f32, cell_size: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let q = (v as f64 / cell_size).floor();
    if q <= i32::MIN as f64 {
        i32::MIN
    } else if q >= i32::MAX as f64 {
        i32::MAX
    } else {
        q as i32
    }
}

fn sanitize_nonneg(v: f32, default: f32, max: f32) -> f32 {
    let max = if max.is_finite() && max >= 0.0 {
        max
    } else {
        0.0
    };
    if v.is_finite() && v >= 0.0 {
        v.min(max)
    } else {
        default.min(max)
    }
}

fn sanitize_positive(v: f32, default: f32, min: f32, max: f32) -> f32 {
    let max = max.max(min);
    if v.is_finite() && v > 0.0 {
        v.clamp(min, max)
    } else {
        default.clamp(min, max)
    }
}

fn sanitize_vec3(v: Vec3) -> Vec3 {
    Vec3::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
        if v.z.is_finite() { v.z } else { 0.0 },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(streamer: &mut WorldStreamer, focus: Vec3, velocity: Vec3, max_ticks: usize) -> usize {
        let mut ticks = 0;
        while ticks < max_ticks {
            streamer.update(focus, velocity);
            ticks += 1;
            if streamer.stats().pending_upgrades == 0 {
                break;
            }
        }
        ticks
    }

    #[test]
    fn deterministic_three_ring_population_on_24x24_world() {
        let cfg = StreamingConfig {
            world_bounds_cells: Some((CellCoord::new(0, 0), CellCoord::new(23, 23))),
            ..StreamingConfig::default()
        };
        let world_center = Vec3::new(1500.0, 0.0, 1500.0);

        let mut a = WorldStreamer::new(cfg.clone());
        let mut b = WorldStreamer::new(cfg);
        let mut ticks_a = 0;
        for _ in 0..200 {
            let ea = a.update(world_center, Vec3::ZERO);
            let eb = b.update(world_center, Vec3::ZERO);
            assert_eq!(ea, eb, "same tick must emit identical events");
            assert_eq!(a.loaded_cells().collect::<Vec<_>>(), b.loaded_cells().collect::<Vec<_>>());
            ticks_a += 1;
            if a.stats().pending_upgrades == 0 {
                break;
            }
        }
        assert!(ticks_a > 1, "budget must stretch population across ticks");
        let stats = a.stats();
        assert!(stats.near > 0, "near ring must populate: {stats:?}");
        assert!(stats.mid > 0, "mid ring must populate: {stats:?}");
        assert!(stats.far > 0, "far ring must populate: {stats:?}");
        assert_eq!(stats.total_loaded, 24 * 24, "far radius covers the full 3 km map");
        assert_eq!(stats.near + stats.mid + stats.far, stats.total_loaded);
        assert_eq!(stats.pending_upgrades, 0);

        let loaded: Vec<(CellCoord, StreamLod)> = a.loaded_cells().collect();
        let mut sorted = loaded.clone();
        sorted.sort_by_key(|(c, _)| *c);
        assert_eq!(loaded, sorted, "loaded_cells must be sorted deterministically");
        assert!(loaded.iter().all(|(c, _)| c.x >= 0 && c.x <= 23 && c.z >= 0 && c.z <= 23));

        // Cell helpers agree on a 125 m grid.
        assert_eq!(a.cell_for_pos(Vec3::new(0.0, 0.0, 0.0)), CellCoord::new(0, 0));
        assert_eq!(a.cell_for_pos(Vec3::new(124.9, 0.0, 125.1)), CellCoord::new(0, 1));
        let c = CellCoord::new(3, 7);
        assert_eq!(a.cell_center(c), Vec3::new(3.5 * 125.0, 0.0, 7.5 * 125.0));
    }

    #[test]
    fn hysteresis_prevents_thrash_across_near_mid_boundary() {
        let cfg = StreamingConfig {
            cell_size_m: 125.0,
            near_radius_m: 100.0,
            mid_radius_m: 150.0,
            far_radius_m: 180.0,
            hysteresis_m: 30.0,
            lookahead_seconds: 0.0,
            max_loads_per_tick: 32,
            max_unloads_per_tick: 32,
            world_bounds_cells: Some((CellCoord::new(-2, -2), CellCoord::new(4, 4))),
            ..StreamingConfig::default()
        };
        // Cell (0, 0) centre is (62.5, 62.5). Focusing at x = 162.5 puts its centre exactly
        // near_radius_m away; oscillating +/- 10 m crosses the raw boundary without crossing
        // the hysteresis band.
        let mut streamer = WorldStreamer::new(cfg);
        let base_focus = Vec3::new(162.5, 0.0, 62.5);
        settle(&mut streamer, base_focus, Vec3::ZERO, 10);
        assert_eq!(streamer.cell_lod(CellCoord::new(0, 0)), StreamLod::Near);
        assert_eq!(streamer.cell_lod(CellCoord::new(2, 0)), StreamLod::Mid);

        for i in 0..80 {
            let offset = if i % 2 == 0 { -10.0 } else { 10.0 };
            let focus = Vec3::new(base_focus.x + offset, 0.0, base_focus.z);
            let events = streamer.update(focus, Vec3::ZERO);
            assert!(
                events.is_empty(),
                "oscillation +/-10 m inside 30 m hysteresis band emitted {events:?}"
            );
            assert_eq!(streamer.cell_lod(CellCoord::new(0, 0)), StreamLod::Near);
            assert_eq!(streamer.cell_lod(CellCoord::new(2, 0)), StreamLod::Mid);
        }
    }

    #[test]
    fn high_speed_loop_respects_budgets_loads_ahead_and_unloads_behind() {
        let cfg = StreamingConfig {
            cell_size_m: 125.0,
            near_radius_m: 220.0,
            mid_radius_m: 500.0,
            far_radius_m: 900.0,
            hysteresis_m: 24.0,
            lookahead_seconds: 1.6,
            max_lookahead_m: 120.0,
            max_loads_per_tick: 6,
            max_unloads_per_tick: 8,
            world_bounds_cells: Some((CellCoord::new(0, 0), CellCoord::new(23, 23))),
        };
        let speed = 200.0 / 3.6; // 55.56 m/s
        let dt = 1.0 / 60.0;
        let radius = 3000.0 / std::f32::consts::TAU; // 3 km loop circumference
        let center = Vec2::new(1500.0, 1500.0);
        let total_ticks = ((3000.0f32 / speed) * 60.0).ceil() as usize;

        let mut streamer = WorldStreamer::new(cfg);
        let mut total_loads = 0usize;
        let mut total_unloads = 0usize;
        let mut max_active = 0usize;
        let mut max_load_burst = 0usize;

        for tick in 0..total_ticks {
            let angle = std::f32::consts::TAU * (tick as f32 * dt * speed) / 3000.0;
            let dir = Vec2::new(-angle.sin(), angle.cos());
            let pos = center + Vec2::new(angle.cos() * radius, angle.sin() * radius);
            let focus = Vec3::new(pos.x, 0.0, pos.y);
            let velocity = Vec3::new(dir.x * speed, 0.0, dir.y * speed);

            let events = streamer.update(focus, velocity);
            let loads = events
                .iter()
                .filter(|e| matches!(e, StreamingEvent::Load { .. } | StreamingEvent::Upgrade { .. }))
                .count();
            let unloads = events
                .iter()
                .filter(|e| matches!(e, StreamingEvent::Downgrade { .. } | StreamingEvent::Unload { .. }))
                .count();
            assert!(loads <= 6, "tick {tick}: loads {loads} exceeded budget");
            assert!(unloads <= 8, "tick {tick}: unloads {unloads} exceeded budget");
            total_loads += events
                .iter()
                .filter(|e| matches!(e, StreamingEvent::Load { .. }))
                .count();
            total_unloads += events
                .iter()
                .filter(|e| matches!(e, StreamingEvent::Unload { .. }))
                .count();
            max_load_burst = max_load_burst.max(loads);
            max_active = max_active.max(streamer.stats().total_loaded);
        }

        assert!(total_loads > 100, "expected substantial loading, got {total_loads}");
        assert!(total_unloads > 100, "expected substantial unloading behind, got {total_unloads}");
        assert!(max_active > 0);
        // Circle area of far ring plus hysteresis and a cell boundary: ~220 cells.
        assert!(max_active <= 280, "active cell count not bounded: {max_active}");
        assert!(max_load_burst <= 6);

        // At one representative tick, cells far ahead are loaded and cells far behind are gone.
        let angle = 0.75f32;
        let dir = Vec2::new(-angle.sin(), angle.cos());
        let pos = center + Vec2::new(angle.cos() * radius, angle.sin() * radius);
        let focus = Vec3::new(pos.x, 0.0, pos.y);
        let velocity = Vec3::new(dir.x * speed, 0.0, dir.y * speed);
        let stream_focus = focus + velocity * 1.6;
        let far_cell = streamer.cell_for_pos(stream_focus + velocity.normalize() * 650.0);
        let behind_cell = streamer.cell_for_pos(focus - velocity.normalize() * 1250.0);
        settle(&mut streamer, focus, velocity, 200);
        assert_ne!(
            streamer.cell_lod(far_cell),
            StreamLod::Unloaded,
            "cell ahead of the vehicle should be loaded"
        );
        assert_eq!(
            streamer.cell_lod(behind_cell),
            StreamLod::Unloaded,
            "cell far behind the vehicle should unload"
        );
    }

    #[test]
    fn invalid_config_and_inputs_never_panic() {
        let bad = StreamingConfig {
            cell_size_m: f32::NAN,
            near_radius_m: f32::INFINITY,
            mid_radius_m: -50.0,
            far_radius_m: f32::NEG_INFINITY,
            hysteresis_m: f32::NAN,
            lookahead_seconds: f32::INFINITY,
            max_lookahead_m: -12.0,
            max_loads_per_tick: 0,
            max_unloads_per_tick: 0,
            world_bounds_cells: Some((CellCoord::new(5, 5), CellCoord::new(-5, -5))),
        };
        let clean = bad.sanitized();
        assert!(clean.cell_size_m.is_finite() && clean.cell_size_m > 0.0);
        assert!(clean.near_radius_m.is_finite() && clean.near_radius_m <= clean.mid_radius_m);
        assert!(clean.mid_radius_m <= clean.far_radius_m && clean.far_radius_m.is_finite());
        assert!(clean.hysteresis_m.is_finite() && clean.hysteresis_m >= 0.0);
        assert!(clean.lookahead_seconds.is_finite() && clean.lookahead_seconds >= 0.0);
        assert!(clean.max_lookahead_m.is_finite() && clean.max_lookahead_m >= 0.0);
        let (lo, hi) = clean.world_bounds_cells.unwrap();
        assert_eq!(lo, CellCoord::new(-5, -5));
        assert_eq!(hi, CellCoord::new(5, 5));

        let mut streamer = WorldStreamer::new(bad);
        let events = streamer.update(
            Vec3::new(f32::NAN, f32::INFINITY, f32::NEG_INFINITY),
            Vec3::new(f32::INFINITY, 0.0, f32::NAN),
        );
        assert!(events.is_empty(), "zero budgets emit no events");
        let stats = streamer.stats();
        assert_eq!(stats.total_loaded, 0);
        for c in [CellCoord::new(0, 0), CellCoord::new(i32::MAX, i32::MIN)] {
            let center = streamer.cell_center(c);
            assert!(center.is_finite());
        }
        let extreme = streamer.cell_for_pos(Vec3::new(f32::MAX, 0.0, f32::MIN));
        assert_eq!(extreme, CellCoord::new(i32::MAX, i32::MIN));
        assert_eq!(
            streamer.cell_for_pos(Vec3::new(f32::NAN, 0.0, f32::NAN)),
            CellCoord::new(0, 0)
        );
        assert_eq!(streamer.cell_lod(CellCoord::new(0, 0)), StreamLod::Unloaded);
    }
}
