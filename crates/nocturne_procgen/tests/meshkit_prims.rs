use glam::{Vec2, Vec3};
use nocturne_procgen::meshkit::*;

fn closed_ok(name: &str, m: &Mesh, expect_vol: Option<f32>) {
    m.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
    let v = m.signed_volume();
    assert!(v > 0.0, "{name}: signed volume {v} not positive");
    if let Some(e) = expect_vol {
        assert!((v - e).abs() / e < 0.08, "{name}: volume {v} vs {e}");
    }
    // closed: every undirected edge used by exactly two triangles (after position welding)
    let mut edges = std::collections::HashMap::new();
    let key = |p: [f32; 3]| ((p[0] * 1024.0).round() as i32, (p[1] * 1024.0).round() as i32, (p[2] * 1024.0).round() as i32);
    for t in m.indices.chunks_exact(3) {
        for k in 0..3 {
            let a = key(m.positions[t[k] as usize]);
            let b = key(m.positions[t[(k + 1) % 3] as usize]);
            *edges.entry((a, b)).or_insert(0) += 1;
        }
    }
    for (&(a, b), &c) in &edges {
        assert_eq!(c, 1, "{name}: directed edge used {c} times");
        assert!(edges.contains_key(&(b, a)), "{name}: open edge");
    }
}

#[test]
fn primitives_closed_and_outward() {
    closed_ok("box", &box_(Vec3::new(1.0, 0.5, 0.25)), Some(8.0 * 0.5 * 0.25 * 1.0));
    closed_ok("bevel", &bevel_box(Vec3::new(1.0, 1.0, 1.0), 0.1, 2), Some(8.0 * 0.99));
    closed_ok("cyl", &cylinder(0.5, 1.0, 32, 0.0), Some(std::f32::consts::PI * 0.25));
    closed_ok("cylb", &cylinder(0.5, 1.0, 32, 0.05), None);
    closed_ok("cone", &cone(0.5, 1.0, 24), Some(std::f32::consts::PI * 0.25 / 3.0));
    closed_ok("tube", &tube(0.5, 0.4, 1.0, 24, 0.0), None);
    closed_ok("sphere", &uv_sphere(0.5, 24, 12), Some(4.0 / 3.0 * std::f32::consts::PI * 0.125));
    closed_ok("capsule", &capsule(0.3, 0.6, 16, 4), None);
    closed_ok("torus", &torus(0.5, 0.1, 24, 12), Some(2.0 * std::f32::consts::PI.powi(2) * 0.5 * 0.01));
    closed_ok("ico", &icosphere(1.0, 2), None);
    closed_ok("wedge", &wedge(Vec3::new(1.0, 1.0, 2.0)), Some(1.0));
    closed_ok("stairs", &stairs(1.0, 1.0, 2.0, 5), None);
    closed_ok("extrude", &extrude(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)], 2.0), Some(2.0));
    closed_ok("ibeam", &i_beam(2.0, 0.2, 0.3, 0.02, 0.01), None);
    closed_ok("arch", &arch(1.0, 1.0, 0.3, 0.5, 12), None);
    closed_ok("corr", &corrugated_panel(2.0, 2.0, 0.2, 0.03, 0.004), None);
    closed_ok("pipe", &pipe(&[Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 0.0)], 0.1, 12, 0.4), None);
    closed_ok("lattice", &lattice_beam(3.0, 0.4, 5, 0.03), None);
}

#[test]
fn bevel_box_uv_scale_is_metric() {
    let m = box_(Vec3::new(1.0, 1.0, 1.0));
    let b = m.bounds();
    assert!((b.max.x - 1.0).abs() < 1e-5);
    // +Z face UV spans 2 units for a 2 m face
    let (mut umin, mut umax) = (f32::MAX, f32::MIN);
    for i in 0..m.positions.len() {
        if m.normals[i][2] > 0.9 {
            umin = umin.min(m.uvs[i][0]);
            umax = umax.max(m.uvs[i][0]);
        }
    }
    assert!((umax - umin - 2.0).abs() < 1e-4);
}

#[test]
fn ops_work() {
    let mut m = bevel_box(Vec3::splat(0.5), 0.05, 2);
    let tri0 = m.tri_count();
    let s = m.subdivided();
    assert_eq!(s.tri_count(), tri0 * 4);
    m.shade_flat();
    m.validate().unwrap();
    let mir = cone(0.5, 1.0, 12).transformed(&glam::Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)));
    assert!(mir.signed_volume() > 0.0, "mirror must fix winding");
    let mut r = icosphere(1.0, 2);
    r.bake_ao(8, 1.0, 1.0);
    r.validate().unwrap();
    let w = bevel_box(Vec3::ONE, 0.1, 1).array_radial(4, Vec3::Y, Vec3::ZERO);
    w.validate().unwrap();
}
