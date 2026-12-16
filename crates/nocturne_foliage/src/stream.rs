//! Tile cache for streamed foliage scatter results.

use std::collections::HashMap;

use nocturne_terrain::{TileCoord, WorldTerrain};

use crate::palette::FoliageBlueprint;
use crate::scatter::{scatter_tile, TileFoliage};

/// Caches deterministic [`TileFoliage`] results keyed by [`TileCoord`].
///
/// Generation is synchronous here; a streaming driver can call `get_or_generate` on a worker
/// thread or drive [`scatter_tile`] itself and insert results.
#[derive(Clone, Debug, Default)]
pub struct FoliageCache {
    tiles: HashMap<TileCoord, TileFoliage>,
}

impl FoliageCache {
    pub fn new() -> Self {
        Self { tiles: HashMap::new() }
    }

    /// Return the cached tile, generating and storing it from `coord`, `terrain` and `blueprint`
    /// when absent. Deterministic: evicting and regenerating yields an identical tile.
    pub fn get_or_generate(
        &mut self,
        coord: TileCoord,
        terrain: &WorldTerrain,
        blueprint: &FoliageBlueprint,
    ) -> &TileFoliage {
        self.tiles
            .entry(coord)
            .or_insert_with(|| scatter_tile(coord, terrain, blueprint))
    }

    /// Read a cached tile without generating it.
    pub fn get(&self, coord: TileCoord) -> Option<&TileFoliage> {
        self.tiles.get(&coord)
    }

    /// Remove one tile from the cache, returning whether it was present.
    pub fn evict(&mut self, coord: TileCoord) -> bool {
        self.tiles.remove(&coord).is_some()
    }

    /// Keep only the tiles listed in `keep`; evicts and returns how many others were removed.
    pub fn retain_coords(&mut self, keep: &[TileCoord]) -> usize {
        let before = self.tiles.len();
        self.tiles.retain(|coord, _| keep.contains(coord));
        before - self.tiles.len()
    }

    /// Remove all cached tiles.
    pub fn clear(&mut self) {
        self.tiles.clear();
    }

    /// Number of cached tiles.
    pub fn active_tiles(&self) -> usize {
        self.tiles.len()
    }

    /// Total number of instances across all cached tiles.
    pub fn total_instances(&self) -> usize {
        self.tiles.values().map(|t| t.instances.len()).sum()
    }
}
