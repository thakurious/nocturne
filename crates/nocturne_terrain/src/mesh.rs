//! LOD tile mesher: tile-local `MeshData` with crack-free edge skirts, vertex-baked colours and optional
//! physics heightfield slices.

use glam::Vec3;
use nocturne_core::{Aabb, Heightfield, MeshData};

use crate::biomes::{BiomeKind, BiomeSample};
use crate::coords::{TileCoord, WorldPos};
use crate::field::WorldTerrain;

/// Highest LOD index (coarsest ring).
pub const MAX_LOD: u8 = 4;
/// Grid cells per tile edge for each LOD level (`64, 32, 16, 8, 4`).
pub const LOD_CELLS: [usize; 5] = [64, 32, 16, 8, 4];

/// Grid cells per tile edge at `lod` (clamped to `0..=MAX_LOD`).
pub fn cells_for_lod(lod: u8) -> usize {
    LOD_CELLS[lod.min(MAX_LOD) as usize]
}

/// One renderer-ready terrain tile.
#[derive(Clone, Debug)]
pub struct TileMeshData {
    pub coord: TileCoord,
    pub lod: u8,
    pub origin: WorldPos,
    /// Positions are tile-local (`x,z` in `[0, tile_size]`, `y` world height). Translate the mesh by
    /// `(tile.origin - render_origin) as Vec3` for camera-relative rendering.
    pub mesh: MeshData,
    pub local_aabb: Aabb,
    /// Collision slice, populated at LOD 0 (65x65, 2 m) and LOD 1 (33x33, 4 m).
    pub heightfield: Option<Heightfield>,
}

fn vertex_color(terrain: &WorldTerrain, x: f64, z: f64, sample: &BiomeSample, cavity_ao: f32) -> [f32; 4] {
    let mut rgb = [0.0f32; 3];
    for i in 0..BiomeKind::COUNT {
        let w = sample.weights[i].max(0.0);
        let tint = terrain.biome_tint(BiomeKind::ALL[i]);
        rgb[0] += w * tint[0];
        rgb[1] += w * tint[1];
        rgb[2] += w * tint[2];
    }
    terrain.blend_pad_tint(x, z, &mut rgb);
    // Grounded linear albedos: asphalt, dirt track and snow (the material shader multiplies these
    // linearly and separately multiplies AO by alpha).
    let road = [0.06, 0.06, 0.065];
    let dirt = [0.20, 0.14, 0.08];
    let snow = [0.78, 0.80, 0.84];
    for (c, v) in rgb.iter_mut().enumerate() {
        let mut out = *v;
        out += (road[c] - out) * sample.road_blend.clamp(0.0, 1.0);
        out += (dirt[c] - out) * sample.dirt_track_blend.clamp(0.0, 1.0);
        out += (snow[c] - out) * sample.snow.clamp(0.0, 1.0);
        if sample.water_depth > 0.0 {
            let wet = (sample.water_depth * 0.12).min(0.3);
            out *= 1.0 - wet * 0.4;
        }
        *v = out.clamp(0.0, 1.0);
    }
    // Alpha is baked cavity AO (linear multiplier in the shader), never moisture.
    [rgb[0], rgb[1], rgb[2], cavity_ao.clamp(0.60, 1.0)]
}

/// Build a tile mesh at `lod` (clamped to `0..=MAX_LOD`).
pub fn build_tile_mesh(terrain: &WorldTerrain, coord: TileCoord, lod: u8) -> TileMeshData {
    let lod = lod.min(MAX_LOD);
    let cells = cells_for_lod(lod);
    let tile_size_f64 = terrain.config().tile_size.max(1e-3);
    let cell_f64 = tile_size_f64 / cells as f64;
    let cell_f32 = cell_f64 as f32;
    let base_ix = coord.tx as i64 * cells as i64;
    let base_iz = coord.tz as i64 * cells as i64;

    // Height grid with a one-cell halo so edge normals are central differences too.
    let gw = cells + 3;
    let mut grid = vec![0.0f32; gw * gw];
    for gz in 0..gw {
        let z = (base_iz + gz as i64 - 1) as f64 * cell_f64;
        for gx in 0..gw {
            let x = (base_ix + gx as i64 - 1) as f64 * cell_f64;
            grid[gz * gw + gx] = terrain.sample_height(x, z);
        }
    }

    let vw = cells + 1;
    let mut mesh = MeshData::default();
    let vert_count = vw * vw;
    let border_len = 4 * cells;
    mesh.positions.reserve(vert_count + border_len);
    mesh.normals.reserve(vert_count + border_len);
    mesh.tangents.reserve(vert_count + border_len);
    mesh.uvs.reserve(vert_count + border_len);
    mesh.colors.reserve(vert_count + border_len);

    for kz in 0..=cells {
        for kx in 0..=cells {
            let h = grid[(kz + 1) * gw + (kx + 1)];
            let hx0 = grid[(kz + 1) * gw + kx];
            let hx1 = grid[(kz + 1) * gw + kx + 2];
            let hz0 = grid[kz * gw + kx + 1];
            let hz1 = grid[(kz + 2) * gw + kx + 1];
            let dx = (hx1 - hx0) / (2.0 * cell_f32);
            let dz = (hz1 - hz0) / (2.0 * cell_f32);
            let mut normal = Vec3::new(-dx, 1.0, -dz).normalize_or_zero();
            if normal.length_squared() < 0.5 {
                normal = Vec3::Y;
            }
            let raw_tangent = Vec3::new(1.0, dx, 0.0).normalize_or_zero();
            let tangent = (raw_tangent - normal * normal.dot(raw_tangent)).normalize_or_zero();
            let tangent = if tangent.length_squared() < 0.5 { Vec3::X } else { tangent };

            let xw = (base_ix + kx as i64) as f64 * cell_f64;
            let zw = (base_iz + kz as i64) as f64 * cell_f64;
            let sample = terrain.sample_biome_with_normal(xw, zw, h, normal.y);
            // Baked cavity AO from 1-ring halo curvature: flat ground and ridges stay bright (~1.0),
            // concave valleys and erosion gullies darken smoothly toward 0.60.
            let curvature = (h - 0.25 * (hx0 + hx1 + hz0 + hz1)) / cell_f32;
            let cavity_ao = (1.0 + 1.5 * curvature).clamp(0.60, 1.0);
            let color = vertex_color(terrain, xw, zw, &sample, cavity_ao);

            mesh.positions.push([kx as f32 * cell_f32, h, kz as f32 * cell_f32]);
            mesh.normals.push(normal.to_array());
            mesh.tangents.push([tangent.x, tangent.y, tangent.z, -1.0]);
            mesh.uvs.push([xw as f32, zw as f32]);
            mesh.colors.push(color);
        }
    }

    // Same cell diagonal as the physics heightfield so rendered and collided surfaces agree at LOD 0.
    let w = vw as u32;
    for kz in 0..cells {
        for kx in 0..cells {
            let i = (kz * vw + kx) as u32;
            mesh.indices.extend_from_slice(&[i, i + w, i + w + 1, i, i + w + 1, i + 1]);
        }
    }

    // Border loop clockwise from above, then drop a copy of it using edge normals. The skirt is at
    // least 2.5 cells deep (and deeper along steep cliff edges) so mixed LOD rings never show sky.
    let mut border: Vec<(u32, f32)> = Vec::with_capacity(border_len);
    let border_drop = |kx: usize, kz: usize| -> f32 {
        let gi = (kz + 1) * gw + (kx + 1);
        let slope = (grid[gi + 1] - grid[gi - 1])
            .abs()
            .max((grid[gi + gw] - grid[gi - gw]).abs());
        (2.5 * cell_f32 + slope * 1.5).max(4.0)
    };
    for kx in 0..=cells {
        border.push((kx as u32, border_drop(kx, 0)));
    }
    for kz in 1..=cells {
        border.push(((kz * vw + cells) as u32, border_drop(cells, kz)));
    }
    for kx in (0..cells).rev() {
        border.push(((cells * vw + kx) as u32, border_drop(kx, cells)));
    }
    for kz in (1..cells).rev() {
        border.push(((kz * vw) as u32, border_drop(0, kz)));
    }
    let base = mesh.positions.len() as u32;
    for &(b, drop) in &border {
        let p = mesh.positions[b as usize];
        mesh.positions.push([p[0], p[1] - drop, p[2]]);
        mesh.normals.push(mesh.normals[b as usize]);
        mesh.tangents.push(mesh.tangents[b as usize]);
        mesh.uvs.push(mesh.uvs[b as usize]);
        mesh.colors.push(mesh.colors[b as usize]);
    }
    let k = border.len() as u32;
    for j in 0..k {
        let a = border[j as usize].0;
        let b = border[((j + 1) % k) as usize].0;
        let ad = base + j;
        let bd = base + (j + 1) % k;
        mesh.indices.extend_from_slice(&[a, b, ad, b, bd, ad]);
    }

    let local_aabb = mesh.aabb();
    let heightfield = if lod <= 1 {
        let n = cells + 1;
        let mut heights = Vec::with_capacity(n * n);
        for kz in 0..=cells {
            for kx in 0..=cells {
                heights.push(grid[(kz + 1) * gw + (kx + 1)]);
            }
        }
        let origin = Vec3::new(
            coord.tx as f32 * tile_size_f64 as f32,
            0.0,
            coord.tz as f32 * tile_size_f64 as f32,
        );
        Some(Heightfield { nx: n, nz: n, cell: cell_f32, origin, heights })
    } else {
        None
    };

    TileMeshData { coord, lod, origin: coord.world_origin(tile_size_f64), mesh, local_aabb, heightfield }
}
