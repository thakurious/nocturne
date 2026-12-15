//! Probe the vx9_next iron sights: print text pictures of the raised rear sight and the front sight post as seen
//! along the bore, the opening in the rear sight, and the top centre of the front post. No GPU needed.

use glam::{EulerRot, Mat4, Quat, Vec3};
use nocturne_asset::{load_glb_file, parse_parts_pose_json};
use nocturne_trace::MeshBvh;
use std::path::PathBuf;

fn posed_positions(p: &nocturne_asset::ImportedPart, delta: &Mat4) -> Vec<[f32; 3]> {
    let m = *delta * p.local.matrix();
    p.mesh.positions.iter().map(|q| m.transform_point3(Vec3::from_array(*q)).to_array()).collect()
}

fn bounds(pos: &[[f32; 3]]) -> (Vec3, Vec3) {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in pos {
        let v = Vec3::from_array(*p);
        lo = lo.min(v);
        hi = hi.max(v);
    }
    (lo, hi)
}

fn hits(bvh: &MeshBvh, x: f32, y: f32) -> bool {
    bvh.intersect(Vec3::new(x, y, 1.0), Vec3::NEG_Z, 0.0, 2.0).is_some()
}

fn picture(bvh: &MeshBvh, cx: f32, cy: f32, label: &str) -> (f32, f32) {
    // 30 mm square, 0.5 mm per character: 60 x 60.
    let step = 0.0005f32;
    let half = 30.0 * 0.5 * step * 2.0;
    println!("{label}: 30 mm square centred at x={cx:.5} y={cy:.5} m, 0.5 mm/char (# = hit, . = clear)");
    let rows = 60usize;
    let cols = 60usize;
    for r in 0..rows {
        let y = cy + half - (r as f32 + 0.5) * step;
        let mut s = String::with_capacity(cols);
        for c in 0..cols {
            let x = cx - half + (c as f32 + 0.5) * step;
            s.push(if hits(bvh, x, y) { '#' } else { '.' });
        }
        println!("{s}");
    }
    (cx - half, cy + half)
}

/// Find the opening in the rear sight: free space along the bore inside the part's XY bounds that is either enclosed
/// or open only at the top (a notch between two ears). Returns (centre, size) in gun-local X/Y.
fn find_opening(bvh: &MeshBvh, lo: Vec3, hi: Vec3) -> Vec<(Vec3, Vec3)> {
    let step = 0.0001f32;
    let nx = (((hi.x - lo.x) / step).ceil() as usize).max(1) + 1;
    let ny = (((hi.y - lo.y) / step).ceil() as usize).max(1) + 1;
    let cell = |ix: usize, iy: usize| -> bool { !hits(bvh, lo.x + ix as f32 * step, lo.y + iy as f32 * step) };
    let mut free = vec![false; nx * ny];
    for iy in 0..ny {
        for ix in 0..nx {
            free[iy * nx + ix] = cell(ix, iy);
        }
    }
    let mut seen = vec![false; nx * ny];
    let mut out = Vec::new();
    for iy in 0..ny {
        for ix in 0..nx {
            let start = iy * nx + ix;
            if !free[start] || seen[start] {
                continue;
            }
            let mut stack = vec![start];
            seen[start] = true;
            let mut cells: Vec<(usize, usize)> = Vec::new();
            let (mut min_x, mut max_x, mut min_y, mut max_y) = (ix, ix, iy, iy);
            let (mut edge_l, mut edge_r, mut edge_b, mut edge_t) = (false, false, false, false);
            while let Some(c) = stack.pop() {
                let (x, y) = (c % nx, c / nx);
                cells.push((x, y));
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                edge_l |= x == 0;
                edge_r |= x + 1 == nx;
                edge_b |= y == 0;
                edge_t |= y + 1 == ny;
                for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                    let (nx2, ny2) = (x as isize + dx, y as isize + dy);
                    if nx2 < 0 || ny2 < 0 || nx2 >= nx as isize || ny2 >= ny as isize {
                        continue;
                    }
                    let n = ny2 as usize * nx + nx2 as usize;
                    if free[n] && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
            // An enclosed hole touches no edge; a top-open notch touches the top edge only and is bounded left, right
            // and below by the sight. Everything else is the outside air around the part.
            let enclosed = !edge_l && !edge_r && !edge_b && !edge_t;
            let top_notch = edge_t && !edge_l && !edge_r && !edge_b;
            if enclosed || top_notch {
                let x0 = lo.x + min_x as f32 * step;
                let x1 = lo.x + max_x as f32 * step;
                let y0 = lo.y + min_y as f32 * step;
                let y1 = lo.y + max_y as f32 * step;
                let centre = Vec3::new((x0 + x1) * 0.5, (y0 + y1) * 0.5, 0.0);
                let size = Vec3::new(x1 - x0, y1 - y0, 0.0);
                out.push((centre, size));
                let _ = cells.len();
            }
        }
    }
    // Largest opening first: the sight picture uses the main aperture or notch.
    out.sort_by(|a, b| (b.1.x * b.1.y).total_cmp(&(a.1.x * a.1.y)));
    out
}

fn main() {
    let root = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../assets"));
    let dir = root.join("weapons/vx9_next");
    let model = load_glb_file(&dir.join("vx9_low.glb")).expect("load vx9_low.glb");
    let spec = parse_parts_pose_json(&std::fs::read_to_string(dir.join("vx9_parts.json")).expect("read vx9_parts.json")).expect("parse vx9_parts.json");

    let rear = model.parts.iter().find(|p| p.name == "rear_flip_sight").expect("rear_flip_sight part");
    let rs = spec.part("rear_flip_sight").expect("rear_flip_sight spec");
    let q = Quat::from_euler(EulerRot::XYZ, rs.extreme_rotate_deg.x.to_radians(), rs.extreme_rotate_deg.y.to_radians(), rs.extreme_rotate_deg.z.to_radians());
    let rear_delta = Mat4::from_translation(rs.pivot + rs.extreme_translate) * Mat4::from_quat(q) * Mat4::from_translation(-rs.pivot);
    let rear_pos = posed_positions(rear, &rear_delta);
    let rear_bvh = MeshBvh::build(&rear_pos, &rear.mesh.indices);
    let (rlo, rhi) = bounds(&rear_pos);
    let rear_cx = (rlo.x + rhi.x) * 0.5;
    let rear_top = rhi.y;
    picture(&rear_bvh, rear_cx, rear_top, "(a) raised rear sight");

    let front = model.parts.iter().find(|p| p.name == "front_sight_post").expect("front_sight_post part");
    let front_pos = posed_positions(front, &Mat4::IDENTITY);
    let front_bvh = MeshBvh::build(&front_pos, &front.mesh.indices);
    let (flo, fhi) = bounds(&front_pos);
    let front_cx = (flo.x + fhi.x) * 0.5;
    picture(&front_bvh, front_cx, fhi.y, "(b) front sight post");

    // Top centre of the front post: centre of the top face (vertices within 0.2 mm of the maximum Y).
    let mut top = Vec::new();
    for p in &front_pos {
        if p[1] >= fhi.y - 0.0002 {
            top.push(Vec3::from_array(*p));
        }
    }
    let (mut tlo, mut thi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in &top {
        tlo = tlo.min(*v);
        thi = thi.max(*v);
    }
    let top_centre = (tlo + thi) * 0.5;

    println!("(c) rear sight opening (gun-local X/Y):");
    let openings = find_opening(&rear_bvh, rlo, rhi);
    if openings.is_empty() {
        println!("  none: the raised rear sight has no enclosed hole and no top notch");
    } else {
        for (i, (c, s)) in openings.iter().enumerate() {
            println!("  opening {i}: centre x={:.6} y={:.6} m, size {:.6} x {:.6} m", c.x, c.y, s.x, s.y);
        }
    }
    println!("(d) front sight post top centre (gun-local): x={:.6} y={:.6} z={:.6} m (top y={:.6})", top_centre.x, top_centre.y, top_centre.z, fhi.y);
    println!("rear sight bounds x {:.5}..{:.5}, y {:.5}..{:.5}, z {:.5}..{:.5}", rlo.x, rhi.x, rlo.y, rhi.y, rlo.z, rhi.z);
    println!("front post bounds x {:.5}..{:.5}, y {:.5}..{:.5}, z {:.5}..{:.5}", flo.x, fhi.x, flo.y, fhi.y, flo.z, fhi.z);
}
