//! Hollow-shell / plank fracture for crates, wooden boxes and thin wall panels.
//!
//! The source box is decomposed into six non-overlapping shell panels (top, bottom, four walls) with a real
//! empty interior cavity, then every panel is fractured into elongated planks/splinters along its grain.

use crate::config::FractureOptions;
use crate::shard::FractureResult;
use crate::voronoi::{
    box_mesh, fracture_source_polyhedron, polyhedron_from_mesh, signed_volume_centroid, FracturePattern,
};
use glam::Vec3;

struct Panel {
    center: Vec3,
    size: Vec3,
    /// Preferred grain direction for wood panels.
    grain: Vec3,
}

fn make_panels(size: Vec3, thickness: f32) -> (Vec<Panel>, f32) {
    let half = size * 0.5;
    let t = thickness;
    let side_y = (size.y - 2.0 * t).max(1e-4);
    let side_x = (size.x - 2.0 * t).max(1e-4);
    let x_grain = if size.x >= size.z { Vec3::X } else { Vec3::Z };

    let panels = vec![
        // Top and bottom panels.
        Panel {
            center: Vec3::new(0.0, half.y - t * 0.5, 0.0),
            size: Vec3::new(size.x, t, size.z),
            grain: x_grain,
        },
        Panel {
            center: Vec3::new(0.0, -(half.y - t * 0.5), 0.0),
            size: Vec3::new(size.x, t, size.z),
            grain: x_grain,
        },
        // Left and right walls (vertical planks).
        Panel {
            center: Vec3::new(-(half.x - t * 0.5), 0.0, 0.0),
            size: Vec3::new(t, side_y, size.z),
            grain: Vec3::Y,
        },
        Panel {
            center: Vec3::new(half.x - t * 0.5, 0.0, 0.0),
            size: Vec3::new(t, side_y, size.z),
            grain: Vec3::Y,
        },
        // Front and back walls (vertical planks).
        Panel {
            center: Vec3::new(0.0, 0.0, half.z - t * 0.5),
            size: Vec3::new(side_x, side_y, t),
            grain: Vec3::Y,
        },
        Panel {
            center: Vec3::new(0.0, 0.0, -(half.z - t * 0.5)),
            size: Vec3::new(side_x, side_y, t),
            grain: Vec3::Y,
        },
    ];
    let inner = Vec3::new(
        (size.x - 2.0 * t).max(0.0),
        (size.y - 2.0 * t).max(0.0),
        (size.z - 2.0 * t).max(0.0),
    );
    let shell_volume = (size.x * size.y * size.z - inner.x * inner.y * inner.z).max(0.0);
    (panels, shell_volume)
}

fn allocate_planks(panels: &[Panel], shard_count: usize) -> Vec<usize> {
    let n = panels.len();
    if shard_count == 0 {
        return vec![0; n];
    }
    let total = shard_count.max(n);
    let areas: Vec<f32> = panels
        .iter()
        .map(|p| {
            let dims = p.size.abs();
            dims.x * dims.y + dims.y * dims.z + dims.z * dims.x
        })
        .collect();
    let area_sum: f32 = areas.iter().sum::<f32>().max(1e-9);
    let ideals: Vec<f32> = areas.iter().map(|&a| a / area_sum * total as f32).collect();
    let mut counts: Vec<usize> = ideals.iter().map(|v| (v.floor() as usize).max(1)).collect();
    let mut assigned: usize = counts.iter().sum();
    if assigned < total {
        let mut remainders: Vec<(f32, usize)> = ideals
            .iter()
            .enumerate()
            .map(|(i, v)| (v - v.floor(), i))
            .collect();
        remainders.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        let mut cursor = 0usize;
        while assigned < total {
            counts[remainders[cursor % n].1] += 1;
            cursor += 1;
            assigned += 1;
        }
    } else {
        while assigned > total {
            let mut best = 0usize;
            let mut best_count = 1usize;
            for (i, &c) in counts.iter().enumerate() {
                if c > best_count {
                    best_count = c;
                    best = i;
                }
            }
            if best_count <= 1 {
                break;
            }
            counts[best] -= 1;
            assigned -= 1;
        }
    }
    counts
}

/// Fracture a hollow box of full extents `size` into realistic planks/splinters.
///
/// `wall_thickness` is the plank thickness in metres and `shard_count` the requested number of plank pieces
/// (at least six, one per shell panel). The interior cavity is genuinely empty: the summed volume matches
/// the shell volume, not a solid filled block.
pub fn fracture_hollow_box(
    size: Vec3,
    wall_thickness: f32,
    shard_count: usize,
    seed: u32,
    density: f32,
) -> FractureResult {
    let grain = if size.x.is_finite() && size.y.is_finite() && size.z.is_finite() {
        if size.y >= size.x.max(size.z) {
            Vec3::Y
        } else if size.x >= size.z {
            Vec3::X
        } else {
            Vec3::Z
        }
    } else {
        Vec3::Y
    };
    let pattern = FracturePattern::WoodSplinters { grain_axis: grain, anisotropy: 2.6 };
    let options = FractureOptions::wood(0.008, grain);
    fracture_hollow_box_with_options(
        size,
        wall_thickness,
        shard_count,
        pattern,
        seed,
        density,
        options,
    )
}

/// Hollow-shell fracture with explicit seed pattern and interior relief options.
#[allow(clippy::too_many_arguments)]
pub fn fracture_hollow_box_with_options(
    size: Vec3,
    wall_thickness: f32,
    shard_count: usize,
    pattern: FracturePattern,
    seed: u32,
    density: f32,
    options: FractureOptions,
) -> FractureResult {
    let sx = if size.x.is_finite() { size.x.abs().max(1e-3) } else { 1.0 };
    let sy = if size.y.is_finite() { size.y.abs().max(1e-3) } else { 1.0 };
    let sz = if size.z.is_finite() { size.z.abs().max(1e-3) } else { 1.0 };
    let size = Vec3::new(sx, sy, sz);
    let min_dim = sx.min(sy).min(sz);
    let t = if wall_thickness.is_finite() && wall_thickness > 0.0 {
        wall_thickness.clamp(min_dim * 0.005, min_dim * 0.42)
    } else {
        (min_dim * 0.06).clamp(0.008, min_dim * 0.42)
    };
    let (panels, source_volume) = make_panels(size, t);
    if shard_count == 0 {
        return FractureResult { shards: Vec::new(), total_volume: 0.0, source_volume };
    }
    let counts = allocate_planks(&panels, shard_count);
    let mut shards = Vec::new();
    for (panel_idx, panel) in panels.iter().enumerate() {
        let count = counts[panel_idx];
        if count == 0 {
            continue;
        }
        let mut mesh = box_mesh(panel.size);
        for p in &mut mesh.positions {
            p[0] += panel.center.x;
            p[1] += panel.center.y;
            p[2] += panel.center.z;
        }
        let Some(source) = polyhedron_from_mesh(&mesh) else {
            continue;
        };
        let (vol, _) = signed_volume_centroid(&source);
        if vol.abs() <= 1e-12 {
            continue;
        }
        let panel_pattern = match pattern {
            FracturePattern::WoodSplinters { anisotropy, .. } => {
                FracturePattern::WoodSplinters { grain_axis: panel.grain, anisotropy }
            }
            other => other,
        };
        let mut local_options = options;
        if local_options.grain_axis.is_some() {
            local_options.grain_axis = Some(panel.grain);
        }
        let panel_seed = seed
            .wrapping_mul(0x9E37_79B9)
            .wrapping_add((panel_idx as u32 + 1).wrapping_mul(0x85EB_CA6B));
        let noise_seed = (panel_seed as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ 0xA076_1D64_78BD_642F;
        let mut pieces = fracture_source_polyhedron(
            &source,
            count,
            panel_pattern,
            panel_seed,
            density,
            &local_options,
            noise_seed,
        );
        // Contacts are panel-local; hollow planks are spawned as individual bodies.
        for piece in &mut pieces {
            piece.contacts.clear();
        }
        shards.extend(pieces);
    }
    let total_volume: f32 = shards.iter().map(|s| s.volume).sum();
    FractureResult { shards, total_volume, source_volume }
}
