//! Camera-relative f64 world coordinates.
//!
//! A 5 km (or 500 km) world cannot be addressed in f32 without jitter: near 500 km an f32 step is ~3 cm.
//! World positions stay in f64; rendering and physics use `relative_to` against a floating render origin so
//! vertex and object coordinates stay small.

use glam::Vec3;

/// Absolute world position in metres (f64 for large-world precision).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldPos {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl WorldPos {
    pub const ORIGIN: Self = Self { x: 0.0, y: 0.0, z: 0.0 };

    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn from_vec3(v: Vec3) -> Self {
        Self { x: v.x as f64, y: v.y as f64, z: v.z as f64 }
    }

    /// Position relative to `origin`, converted to f32 for rendering/physics.
    pub fn relative_to(self, origin: WorldPos) -> Vec3 {
        Vec3::new((self.x - origin.x) as f32, (self.y - origin.y) as f32, (self.z - origin.z) as f32)
    }

    /// Horizontal (XZ) distance in metres.
    pub fn distance_xz(self, other: WorldPos) -> f64 {
        let dx = self.x - other.x;
        let dz = self.z - other.z;
        (dx * dx + dz * dz).sqrt()
    }

    /// Tile containing this position. Floor division keeps negative coordinates in the right tile.
    pub fn tile_coord(self, tile_size: f64) -> TileCoord {
        if tile_size <= 0.0 {
            return TileCoord { tx: 0, tz: 0 };
        }
        TileCoord { tx: (self.x / tile_size).floor() as i32, tz: (self.z / tile_size).floor() as i32 }
    }
}

/// Integer tile coordinate on the world tile grid (+X east, +Z south).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileCoord {
    pub tx: i32,
    pub tz: i32,
}

impl TileCoord {
    pub const fn new(tx: i32, tz: i32) -> Self {
        Self { tx, tz }
    }

    /// World position of the tile's min-X/min-Z (north-west) corner.
    pub fn world_origin(self, tile_size: f64) -> WorldPos {
        WorldPos::new(self.tx as f64 * tile_size, 0.0, self.tz as f64 * tile_size)
    }

    pub fn world_center(self, tile_size: f64) -> WorldPos {
        let o = self.world_origin(tile_size);
        WorldPos::new(o.x + tile_size * 0.5, 0.0, o.z + tile_size * 0.5)
    }

    /// Neighbouring tile offset by `(dx, dz)`.
    pub fn offset(self, dx: i32, dz: i32) -> Self {
        Self { tx: self.tx + dx, tz: self.tz + dz }
    }
}

/// Tracks a floating render origin. When the camera drifts more than `threshold` metres from the origin
/// (horizontally), the origin snaps to the nearest multiple of `snap_step` and `update` returns `true`
/// so callers refresh camera-relative transforms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OriginShifter {
    pub origin: WorldPos,
    pub snap_step: f64,
    pub threshold: f64,
}

impl Default for OriginShifter {
    fn default() -> Self {
        Self::new(WorldPos::ORIGIN, 256.0, 512.0)
    }
}

impl OriginShifter {
    pub fn new(origin: WorldPos, snap_step: f64, threshold: f64) -> Self {
        Self { origin, snap_step: snap_step.max(1e-3), threshold: threshold.max(0.0) }
    }

    /// Start already centred on `camera`, snapped to `snap_step`.
    pub fn from_camera(camera: WorldPos, snap_step: f64, threshold: f64) -> Self {
        let mut s = Self::new(WorldPos::new(0.0, 0.0, 0.0), snap_step, threshold);
        s.origin = s.snap(camera);
        s
    }

    pub fn origin(&self) -> WorldPos {
        self.origin
    }

    pub fn snap_step(&self) -> f64 {
        self.snap_step
    }

    pub fn threshold(&self) -> f64 {
        self.threshold
    }

    /// Manual snap (e.g., on load/teleport). Returns true if the origin changed.
    pub fn snap_to(&mut self, camera: WorldPos) -> bool {
        let next = self.snap(camera);
        let changed = next != self.origin;
        self.origin = next;
        changed
    }

    /// Update for a new camera position. Returns true when the render origin shifted.
    pub fn update(&mut self, camera: WorldPos) -> bool {
        if camera.distance_xz(self.origin) > self.threshold {
            let next = self.snap(camera);
            let changed = next != self.origin;
            self.origin = next;
            changed
        } else {
            false
        }
    }

    fn snap(&self, p: WorldPos) -> WorldPos {
        let sx = (p.x / self.snap_step).round() * self.snap_step;
        let sz = (p.z / self.snap_step).round() * self.snap_step;
        // Keep y at zero: terrain/world heights are only a few hundred metres, so f32 y stays precise.
        WorldPos::new(sx, 0.0, sz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precision_at_500km_is_sub_millimetre() {
        let cam = WorldPos::new(500_000.0, 0.0, 500_000.0);
        let mut shifter = OriginShifter::from_camera(cam, 256.0, 512.0);
        let origin = shifter.origin();
        assert_eq!(origin.x % 256.0, 0.0);
        assert_eq!(origin.z % 256.0, 0.0);
        let probe = WorldPos::new(500_000.0 + 0.00013, 0.0005, 500_000.0 - 0.00027);
        let rel = probe.relative_to(origin);
        // Without camera-relative coordinates, f32 at 500 km has a step of ~0.031 m.
        let expected_x = (500_000.0 + 0.00013) - origin.x;
        let expected_z = (500_000.0 - 0.00027) - origin.z;
        assert!((rel.x as f64 - expected_x).abs() < 1e-4, "x error {}", (rel.x as f64 - expected_x).abs());
        assert!((rel.z as f64 - expected_z).abs() < 1e-4, "z error {}", (rel.z as f64 - expected_z).abs());
        assert!((rel.y - 0.0005).abs() < 1e-4);
        // Moving the camera a little keeps the origin stable.
        assert!(!shifter.update(WorldPos::new(500_100.0, 0.0, 500_000.0)));
        // Moving beyond threshold shifts the origin and keeps relative offsets small.
        assert!(shifter.update(WorldPos::new(500_700.0, 0.0, 500_000.0)));
        assert_eq!(shifter.origin().x % 256.0, 0.0);
        let near = WorldPos::new(500_700.5, 0.0, 500_000.25).relative_to(shifter.origin());
        assert!(near.x.abs() < 256.0 && near.z.abs() < 256.0);
    }

    #[test]
    fn tile_coords_cover_negative_and_positive_world() {
        assert_eq!(WorldPos::new(0.0, 0.0, 0.0).tile_coord(128.0), TileCoord::new(0, 0));
        assert_eq!(WorldPos::new(-0.01, 0.0, 127.9).tile_coord(128.0), TileCoord::new(-1, 0));
        assert_eq!(WorldPos::new(2559.0, 0.0, 2560.0).tile_coord(128.0), TileCoord::new(19, 20));
        let c = TileCoord::new(-20, -20);
        assert_eq!(c.world_origin(128.0), WorldPos::new(-2560.0, 0.0, -2560.0));
        assert_eq!(c.world_center(128.0), WorldPos::new(-2496.0, 0.0, -2496.0));
        assert_eq!(TileCoord::new(3, -4).offset(-1, 2), TileCoord::new(2, -2));
    }
}
