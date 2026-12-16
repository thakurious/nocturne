// lib/sdf.wgsl: verified signed-distance primitives and operators for Nocturne shaders.
// Self-contained (no #include of common.wgsl). Every function carries an exactness tag:
//   @exact  true Euclidean distance (safe for smooth blends, AO, offsets)
//   @bound  never overestimates the distance (Lipschitz <= 1; safe for raymarching, less accurate offsets)
//   @approx exact zero set, may overestimate in places
// Adapted from gokayfem/shader-skills (MIT) glsl/sdf2d.glsl, glsl/sdf3d.glsl and glsl/operators.glsl
// -- see THIRD_PARTY_NOTICES.md.

/// Circle of radius r. @exact
fn sd_circle(p: vec2f, r: f32) -> f32 {
    return length(p) - r;
}

/// Axis-aligned 2D rectangle with half-extents b. @exact
fn sd_box2(p: vec2f, b: vec2f) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2f(0.0))) + min(max(d.x, d.y), 0.0);
}

/// 2D rounded rectangle with half-extents b and per-corner radii r = (top-right, bottom-right,
/// top-left, bottom-left). @exact
fn sd_round_box2(p: vec2f, b: vec2f, r: vec4f) -> f32 {
    let rxy = select(r.zw, r.xy, p.x > 0.0);
    let rad = select(rxy.y, rxy.x, p.y > 0.0);
    let q = abs(p) - b + rad;
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - rad;
}

/// Unsigned distance to the 2D segment a-b. Handles degenerate zero-length segments. @exact
fn sd_segment2(p: vec2f, a: vec2f, b: vec2f) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let bb = dot(ba, ba);
    if (bb < 1e-12) {
        return length(pa);
    }
    let h = clamp(dot(pa, ba) / bb, 0.0, 1.0);
    return length(pa - ba * h);
}

/// Sphere of radius r. @exact
fn sd_sphere(p: vec3f, r: f32) -> f32 {
    return length(p) - r;
}

/// Axis-aligned 3D box with half-extents b. @exact
fn sd_box(p: vec3f, b: vec3f) -> f32 {
    let q = abs(p) - b;
    return length(max(q, vec3f(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}

/// Box with rounded edges; outer size stays b, r is the edge radius (r <= min(b)). @exact
fn sd_round_box(p: vec3f, b: vec3f, r: f32) -> f32 {
    let q = abs(p) - b + r;
    return length(max(q, vec3f(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0) - r;
}

/// Infinite plane through the origin offset by h along unit normal n. @exact
fn sd_plane(p: vec3f, n: vec3f, h: f32) -> f32 {
    let len = length(n);
    let nn = select(vec3f(0.0, 1.0, 0.0), n / max(len, 1e-8), len > 1e-8);
    return dot(p, nn) + h;
}

/// Capsule: segment a-b swept by radius r. Handles degenerate segments. @exact
fn sd_capsule(p: vec3f, a: vec3f, b: vec3f, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let bb = dot(ba, ba);
    if (bb < 1e-12) {
        return length(pa) - r;
    }
    let h = clamp(dot(pa, ba) / bb, 0.0, 1.0);
    return length(pa - ba * h) - r;
}

/// Vertical capped cylinder from y = -h to y = +h, radius r. @exact
fn sd_cylinder(p: vec3f, h: f32, r: f32) -> f32 {
    let d = abs(vec2f(length(p.xz), p.y)) - vec2f(r, h);
    return min(max(d.x, d.y), 0.0) + length(max(d, vec2f(0.0)));
}

/// Torus in the XZ plane; t.x = major radius, t.y = tube radius. @exact
fn sd_torus(p: vec3f, t: vec2f) -> f32 {
    let q = vec2f(length(p.xz) - t.x, p.y);
    return length(q) - t.y;
}

/// Capped cone (frustum) from y = -h (radius r1) to y = +h (radius r2). Set r2 = 0 for a point. @exact
fn sd_capped_cone(p: vec3f, h: f32, r1: f32, r2: f32) -> f32 {
    let q = vec2f(length(p.xz), p.y);
    let top = vec2f(r2, h);
    let side = vec2f(r2 - r1, 2.0 * h);
    let cap_x = select(r2, r1, q.y < 0.0);
    let to_cap = vec2f(q.x - min(q.x, cap_x), abs(q.y) - h);
    let side_len2 = max(dot(side, side), 1e-12);
    let to_side = q - top + side * clamp(dot(top - q, side) / side_len2, 0.0, 1.0);
    let s = select(1.0, -1.0, to_side.x < 0.0 && to_cap.y < 0.0);
    return s * sqrt(max(min(dot(to_cap, to_cap), dot(to_side, to_side)), 0.0));
}

/// Regular octahedron with vertex distance s. @bound
fn sd_octahedron(p: vec3f, s: f32) -> f32 {
    let q = abs(p);
    return (q.x + q.y + q.z - s) * 0.57735027;
}

/// Ellipsoid with semi-axes r. The zero set is exact; the field is a conservative bound for
/// moderate aspect ratios (march with a reduced step inside very eccentric shapes). @bound
fn sd_ellipsoid(p: vec3f, r: vec3f) -> f32 {
    let rr = max(r, vec3f(1e-6));
    let k0 = length(p / rr);
    let k1 = length(p / (rr * rr));
    if (k1 < 1e-8) {
        return -min(rr.x, min(rr.y, rr.z));
    }
    return k0 * (k0 - 1.0) / k1;
}

/// Polynomial smooth union. Blends where |a - b| < k and bulges outward by at most k/4.
/// Degrades to exact min when k <= 1e-6. @bound
fn op_smooth_union(a: f32, b: f32, k: f32) -> f32 {
    if (k <= 1e-6) {
        return min(a, b);
    }
    let h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

/// Smooth union with C2 cubic transition (no seam in normals/highlights), max bulge k/6. @bound
fn op_smooth_union_cubic(a: f32, b: f32, k: f32) -> f32 {
    if (k <= 1e-6) {
        return min(a, b);
    }
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * h * k * (1.0 / 6.0);
}

/// Smooth intersection, the mirror of op_smooth_union (never less than max(a, b)). @bound
fn op_smooth_intersection(a: f32, b: f32, k: f32) -> f32 {
    if (k <= 1e-6) {
        return max(a, b);
    }
    return -op_smooth_union(-a, -b, k);
}

/// Smooth subtraction: carve `d_cut` out of `d_base`. Degrades to max(d_base, -d_cut) when k <= 1e-6. @bound
fn op_smooth_subtraction(d_cut: f32, d_base: f32, k: f32) -> f32 {
    if (k <= 1e-6) {
        return max(d_base, -d_cut);
    }
    return -op_smooth_union(-d_base, d_cut, k);
}

/// Round a shape by r (grows it outward by r). @exact
fn op_round(d: f32, r: f32) -> f32 {
    return d - r;
}

/// Hollow shell of thickness 2 * thickness around the zero set. @exact
fn op_onion(d: f32, thickness: f32) -> f32 {
    return abs(d) - thickness;
}

/// Limited 3D repetition: returns the local offset within the cell of p nearest the origin,
/// repeated at most limit cells along each axis. Zero spacing is guarded.
/// @bound
fn op_repeat_limited3(p: vec3f, spacing: vec3f, limit: vec3f) -> vec3f {
    let safe_s = select(vec3f(1.0), spacing, abs(spacing) > vec3f(1e-6));
    let lim = max(abs(limit), vec3f(0.0));
    let cell = clamp(floor(p / safe_s + vec3f(0.5)), -lim, lim);
    return p - cell * safe_s;
}
