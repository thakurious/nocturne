// Fused full-GPU NeDO simulation passes: predict, analytical energy gradient,
// hard SDF clearance projection, colored strain-limiter sweeps, and finish.
//
// Bindings:
//   0 EParams uniform
//   1 state: pos_cur | pos_prev | inertial | velocity | prev_vel | pin_targets (3*N each)
//   2 model_f32: vertex_mass | garment_mat[8*G] | face_area | dm[4F] | bend_w | edge_len
//   3 model_u32: vgar | vf_row | vf_faces | vf_local | vh_row | vh_hinges |
//                vh_local | faces | hinges | edges | color_offsets | edge_order | pinned
//   4 colliders: header(2*G) + records(24 floats each: current 12 + prev 12)
//   5 grad_data: grad_in at offset 0 (3*N)

struct EParams {
    n: u32,
    g: u32,
    f_count: u32,
    h_count: u32,
    e_count: u32,
    init_mode: u32,
    stretch_sweeps: u32,
    color_count: u32,
    off_vertex_mass: u32,
    off_garment_mat: u32,
    off_face_area: u32,
    off_dm: u32,
    off_bend_w: u32,
    off_edge_len: u32,
    off_vgar: u32,
    off_vf_row: u32,
    off_vf_faces: u32,
    off_vf_local: u32,
    off_vh_row: u32,
    off_vh_hinges: u32,
    off_vh_local: u32,
    off_faces: u32,
    off_hinges: u32,
    off_edges: u32,
    off_color_offsets: u32,
    off_edge_order: u32,
    off_pinned: u32,
    pad0: u32,
    dt: f32,
    time: f32,
    gravity: f32,
    damping_rate: f32,
    aero_rho: f32,
    body_radius: f32,
    body_stiffness: f32,
    friction_eps: f32,
    margin: f32,
    stretch_lo: f32,
    stretch_hi: f32,
    wind_gust: f32,
    wind_base_x: f32,
    wind_base_y: f32,
    wind_base_z: f32,
    wind_freq: f32,
    wind_swirl: f32,
    wind_phase: f32,
    margin_final: f32,
    pad_f1: f32,
};

@group(0) @binding(0) var<uniform> EP: EParams;
@group(0) @binding(1) var<storage, read_write> st: array<f32>;
@group(0) @binding(2) var<storage, read> mf: array<f32>;
@group(0) @binding(3) var<storage, read> mu32: array<u32>;
@group(0) @binding(4) var<storage, read_write> col: array<f32>;
@group(0) @binding(5) var<storage, read_write> gd: array<f32>;

struct Contact {
    d: f32,
    n: vec3<f32>,
    disp: vec3<f32>,
};

struct Shape {
    kind: u32,
    r: f32,
    a: vec3<f32>,
    b: vec3<f32>,
};

fn base_pos_cur() -> u32 { return 0u; }
fn base_pos_prev() -> u32 { return 3u * EP.n; }
fn base_inertial() -> u32 { return 6u * EP.n; }
fn base_velocity() -> u32 { return 9u * EP.n; }
fn base_prev_vel() -> u32 { return 12u * EP.n; }
fn base_pin_t() -> u32 { return 15u * EP.n; }

fn load_state_vec(base: u32, v: u32) -> vec3<f32> {
    let o = base + v * 3u;
    return vec3<f32>(st[o], st[o + 1u], st[o + 2u]);
}

fn store_state_vec(base: u32, v: u32, p: vec3<f32>) {
    let o = base + v * 3u;
    st[o] = p.x;
    st[o + 1u] = p.y;
    st[o + 2u] = p.z;
}

fn load_shape(off: u32) -> Shape {
    var s: Shape;
    s.kind = u32(col[off]);
    s.r = col[off + 1u];
    s.a = vec3<f32>(col[off + 4u], col[off + 5u], col[off + 6u]);
    s.b = vec3<f32>(col[off + 8u], col[off + 9u], col[off + 10u]);
    return s;
}

fn shape_contact(cs: Shape, prev: Shape, x: vec3<f32>) -> Contact {
    var out: Contact;
    if cs.kind == 0u {
        // plane: a.x = plane y
        out.d = x.y - cs.a.x;
        out.n = vec3<f32>(0.0, 1.0, 0.0);
        out.disp = vec3<f32>(0.0);
        return out;
    }
    if cs.kind == 1u {
        let d = x - cs.a;
        let len = length(d);
        var n = vec3<f32>(0.0, 1.0, 0.0);
        if len > 1e-8 {
            n = d / len;
        }
        out.d = len - cs.r;
        out.n = n;
        var disp = vec3<f32>(0.0);
        if prev.kind == 1u {
            disp = cs.a - prev.a;
        }
        out.disp = disp;
        return out;
    }
    let ab = cs.b - cs.a;
    let l2 = dot(ab, ab);
    var t = 0.0;
    if l2 > 1e-12 {
        t = clamp(dot(x - cs.a, ab) / l2, 0.0, 1.0);
    }
    let q = cs.a + ab * t;
    let d = x - q;
    let len = length(d);
    var n = vec3<f32>(0.0, 1.0, 0.0);
    if len > 1e-8 {
        n = d / len;
    }
    out.d = len - cs.r;
    out.n = n;
    var disp = vec3<f32>(0.0);
    if prev.kind == 2u {
        let pab = prev.a + (prev.b - prev.a) * t;
        disp = q - pab;
    }
    out.disp = disp;
    return out;
}

fn shape_sdf(cs: Shape, x: vec3<f32>) -> Contact {
    return shape_contact(cs, cs, x);
}

fn wind_sample(p: vec3<f32>) -> vec3<f32> {
    let g1 = sin(EP.wind_freq * EP.time + EP.wind_phase);
    let g2 = sin(EP.wind_freq * 2.17 * EP.time + 1.7 + EP.wind_phase * 0.7);
    let gust = 1.0 + EP.wind_gust * (0.62 * g1 + 0.38 * g2);
    let sw = EP.wind_swirl * (1.0 + 0.5 * g2);
    let side = sin(EP.wind_freq * 1.31 * EP.time + p.x * 1.3 + p.y * 0.9 + p.z * 0.7 + EP.wind_phase);
    let lift = cos(EP.wind_freq * 1.73 * EP.time + p.x * 0.8 + p.z * 1.1 + 2.1);
    return vec3<f32>(EP.wind_base_x, EP.wind_base_y, EP.wind_base_z) * gust
        + vec3<f32>(sw * side * 0.4, sw * lift * 0.35, sw * side);
}

fn friction_grad(relative: vec3<f32>, normal: vec3<f32>, load: f32, epsilon: f32) -> vec3<f32> {
    let tangent = relative - normal * dot(relative, normal);
    let dist = length(tangent);
    let ratio = min(dist / epsilon, 1.0);
    var deriv = load;
    if dist < epsilon {
        deriv = load * ratio * (2.0 - ratio);
    }
    if dist > 0.0 {
        var g = (tangent / dist) * deriv;
        g = g - normal * dot(g, normal);
        return g;
    }
    return vec3<f32>(0.0);
}

fn bending_grad(x0: vec3<f32>, x1: vec3<f32>, x2: vec3<f32>, x3: vec3<f32>, weight: f32) -> array<vec3<f32>, 4> {
    let a = x2 - x0;
    let b = x3 - x0;
    let c = x3 - x1;
    let d = x2 - x1;
    let first = cross(a, b);
    let second = cross(c, d);
    let edge = x3 - x2;
    let al = length(first);
    let bl = length(second);
    let el = length(edge);
    var res: array<vec3<f32>, 4>;
    if al < 1e-6 || bl < 1e-6 || el < 1e-6 {
        res[0] = vec3<f32>(0.0);
        res[1] = vec3<f32>(0.0);
        res[2] = vec3<f32>(0.0);
        res[3] = vec3<f32>(0.0);
        return res;
    }
    let n1 = first / al;
    let n2 = second / bl;
    let tangent = edge / el;
    let cr = cross(n1, n2);
    let cosine = dot(n1, n2);
    let sine = dot(tangent, cr);
    let angle = atan2(sine, cosine);
    let scale = weight * angle / max(cosine * cosine + sine * sine, 1e-12);
    let dc = -sine * scale;
    let ds = cosine * scale;
    let t1 = n2 * dc + cross(n2, tangent) * ds;
    let g1 = (t1 - n1 * dot(n1, t1)) / al;
    let t2 = n1 * dc + cross(tangent, n1) * ds;
    let g2 = (t2 - n2 * dot(n2, t2)) / bl;
    let t3 = cr * ds;
    let ge = (t3 - tangent * dot(tangent, t3)) / el;
    let ga = cross(b, g1);
    let gb = cross(g1, a);
    let gc = cross(d, g2);
    let gd2 = cross(g2, c);
    res[0] = -ga - gb;
    res[1] = -gc - gd2;
    res[2] = ga + gd2 - ge;
    res[3] = gb + gc + ge;
    return res;
}

@compute @workgroup_size(64)
fn cs_predict(@builtin(global_invocation_id) gid: vec3<u32>) {
    let v = gid.x;
    if v >= EP.n {
        return;
    }
    let pinned = mu32[EP.off_pinned + v] != 0u;
    let cur = load_state_vec(base_pos_cur(), v);
    store_state_vec(base_pos_prev(), v, cur);
    if pinned {
        let pt = load_state_vec(base_pin_t(), v);
        store_state_vec(base_inertial(), v, pt);
        store_state_vec(base_pos_cur(), v, pt);
        return;
    }
    let vel = load_state_vec(base_velocity(), v);
    var damp = 1.0;
    if EP.damping_rate != 0.0 {
        damp = exp(-EP.damping_rate * EP.dt);
    }
    let inert = cur + vel * (EP.dt * damp);
    store_state_vec(base_inertial(), v, inert);
    var tgt = inert;
    if EP.init_mode == 1u {
        tgt.y = inert.y - EP.gravity * EP.dt * EP.dt;
    } else if EP.init_mode == 2u {
        let pv = load_state_vec(base_prev_vel(), v);
        let dy = clamp((pv.y - vel.y) * EP.dt, 0.0, EP.gravity * EP.dt * EP.dt);
        tgt.y = inert.y - dy;
    }
    store_state_vec(base_pos_cur(), v, tgt);
}

@compute @workgroup_size(64)
fn cs_energy(@builtin(global_invocation_id) gid: vec3<u32>) {
    let v = gid.x;
    if v >= EP.n {
        return;
    }
    let x = load_state_vec(base_pos_cur(), v);
    let inertial = load_state_vec(base_inertial(), v);
    let mass = mf[EP.off_vertex_mass + v];
    let inv_dt2 = 1.0 / (EP.dt * EP.dt);
    var g = (x - inertial) * (mass * inv_dt2);
    g.y = g.y + EP.gravity * mass;

    let vg = mu32[EP.off_vgar + v];
    let mb = EP.off_garment_mat + vg * 8u;
    let mu = mf[mb];
    let bulk = mf[mb + 1u];
    let slope = mf[mb + 2u];
    let drag = mf[mb + 3u];
    let lift = mf[mb + 4u];
    let fric = mf[mb + 5u];

    // Body contact + Coulomb friction.
    let cstart = u32(col[vg * 2u]);
    let cnt = u32(col[vg * 2u + 1u]);
    if cnt > 0u {
        let epsilon = EP.friction_eps * EP.dt;
        let curpos = load_state_vec(base_pos_prev(), v);
        for (var ci: u32 = 0u; ci < cnt; ci = ci + 1u) {
            let off = cstart + ci * 24u;
            let cs = load_shape(off);
            let ps = load_shape(off + 12u);
            let ct = shape_contact(cs, ps, x);
            let pen = max(EP.body_radius - ct.d, 0.0);
            let load = EP.body_stiffness * (pen / EP.body_radius) * pen;
            if load > 0.0 {
                g = g - ct.n * load;
                let rel = x - curpos - ct.disp;
                g = g + friction_grad(rel, ct.n, fric * load, epsilon);
            }
        }
    }

    // Per-vertex incident faces: aerodynamic wind + stretching.
    let vfs = mu32[EP.off_vf_row + v];
    let vfe = mu32[EP.off_vf_row + v + 1u];
    for (var k: u32 = vfs; k < vfe; k = k + 1u) {
        let fi = mu32[EP.off_vf_faces + k];
        let local = mu32[EP.off_vf_local + k];
        let fb = EP.off_faces + fi * 3u;
        let i = mu32[fb];
        let j = mu32[fb + 1u];
        let kk = mu32[fb + 2u];
        let xi = load_state_vec(base_pos_cur(), i);
        let xj = load_state_vec(base_pos_cur(), j);
        let xk = load_state_vec(base_pos_cur(), kk);
        let e1 = xj - xi;
        let e2 = xk - xi;
        let cr = cross(e1, e2);
        let twice = length(cr);
        if twice >= 1e-10 && EP.aero_rho > 0.0 {
            let area = 0.5 * twice;
            let normal = cr / twice;
            let centroid = (xi + xj + xk) / 3.0;
            let vi = load_state_vec(base_velocity(), i);
            let vj = load_state_vec(base_velocity(), j);
            let vk = load_state_vec(base_velocity(), kk);
            let vtri = (vi + vj + vk) / 3.0;
            let vrel = wind_sample(centroid) - vtri;
            let speed = length(vrel);
            let vn = dot(vrel, normal);
            let vt = vrel - normal * vn;
            let force = (normal * (drag * vn) + vt * lift) * (0.5 * EP.aero_rho * area * speed);
            g = g - force / 3.0;
        }
        let a = xj - xi;
        let bv = xk - xi;
        let dmo = EP.off_dm + fi * 4u;
        let d00 = mf[dmo];
        let d01 = mf[dmo + 1u];
        let d10 = mf[dmo + 2u];
        let d11 = mf[dmo + 3u];
        let fa = mf[EP.off_face_area + fi];
        let f0 = a * d00 + bv * d10;
        let f1 = a * d01 + bv * d11;
        let cr2 = cross(f0, f1);
        let det = dot(cr2, cr2);
        let ratio = sqrt(max(det, 1e-20));
        var deriv = (bulk * (ratio - 1.0) - mu) / (2.0 * ratio);
        if det < 1e-20 {
            deriv = slope;
        }
        let p0 = (f0 * mu + cross(f1, cr2) * (2.0 * deriv)) * fa;
        let p1 = (f1 * mu + cross(cr2, f0) * (2.0 * deriv)) * fa;
        let g1 = p0 * d00 + p1 * d01;
        let g2 = p0 * d10 + p1 * d11;
        if local == 0u {
            g = g - g1 - g2;
        } else if local == 1u {
            g = g + g1;
        } else {
            g = g + g2;
        }
    }

    // Per-vertex incident hinges: dihedral bending.
    let vhs = mu32[EP.off_vh_row + v];
    let vhe = mu32[EP.off_vh_row + v + 1u];
    for (var k: u32 = vhs; k < vhe; k = k + 1u) {
        let hi = mu32[EP.off_vh_hinges + k];
        let local = mu32[EP.off_vh_local + k];
        let hb = EP.off_hinges + hi * 4u;
        let x0 = load_state_vec(base_pos_cur(), mu32[hb]);
        let x1 = load_state_vec(base_pos_cur(), mu32[hb + 1u]);
        let x2 = load_state_vec(base_pos_cur(), mu32[hb + 2u]);
        let x3 = load_state_vec(base_pos_cur(), mu32[hb + 3u]);
        let w = mf[EP.off_bend_w + hi];
        let bg = bending_grad(x0, x1, x2, x3, w);
        if local == 0u {
            g = g + bg[0];
        } else if local == 1u {
            g = g + bg[1];
        } else if local == 2u {
            g = g + bg[2];
        } else {
            g = g + bg[3];
        }
    }
    let go = v * 3u;
    gd[go] = g.x;
    gd[go + 1u] = g.y;
    gd[go + 2u] = g.z;
}

@compute @workgroup_size(64)
fn cs_clearance(@builtin(global_invocation_id) gid: vec3<u32>) {
    let v = gid.x;
    if v >= EP.n {
        return;
    }
    let vg = mu32[EP.off_vgar + v];
    let cstart = u32(col[vg * 2u]);
    let cnt = u32(col[vg * 2u + 1u]);
    if cnt == 0u {
        return;
    }
    var p = load_state_vec(base_pos_cur(), v);
    for (var pass_i: u32 = 0u; pass_i < 3u; pass_i = pass_i + 1u) {
        var changed = false;
        for (var ci: u32 = 0u; ci < cnt; ci = ci + 1u) {
            let off = cstart + ci * 24u;
            let cs = load_shape(off);
            let ct = shape_sdf(cs, p);
            let pen = EP.margin - ct.d;
            if pen > 0.0 {
                p = p + ct.n * pen;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    store_state_vec(base_pos_cur(), v, p);
}

@compute @workgroup_size(64)
fn cs_clearance_hard(@builtin(global_invocation_id) gid: vec3<u32>) {
    let v = gid.x;
    if v >= EP.n {
        return;
    }
    let vg = mu32[EP.off_vgar + v];
    let cstart = u32(col[vg * 2u]);
    let cnt = u32(col[vg * 2u + 1u]);
    if cnt == 0u {
        return;
    }
    var p = load_state_vec(base_pos_cur(), v);
    for (var pass_i: u32 = 0u; pass_i < 3u; pass_i = pass_i + 1u) {
        var changed = false;
        for (var ci: u32 = 0u; ci < cnt; ci = ci + 1u) {
            let off = cstart + ci * 24u;
            let cs = load_shape(off);
            let ct = shape_sdf(cs, p);
            let pen = EP.margin_final - ct.d;
            if pen > 0.0 {
                p = p + ct.n * pen;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    store_state_vec(base_pos_cur(), v, p);
}

@compute @workgroup_size(256)
fn cs_clamp_stretch(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let g = wid.x;
    if g >= EP.g {
        return;
    }
    let tid = lid.x;
    let sweeps = EP.stretch_sweeps;
    let table_base = EP.off_color_offsets + g * (EP.color_count + 1u);
    for (var sw: u32 = 0u; sw < sweeps; sw = sw + 1u) {
        for (var c: u32 = 0u; c < EP.color_count; c = c + 1u) {
            let s = mu32[table_base + c];
            let e = mu32[table_base + c + 1u];
            var idx = s + tid;
            loop {
                if idx >= e {
                    break;
                }
                let ei = mu32[EP.off_edge_order + idx];
                let eb = EP.off_edges + ei * 2u;
                let i = mu32[eb];
                let j = mu32[eb + 1u];
                let pin_i = mu32[EP.off_pinned + i] != 0u;
                let pin_j = mu32[EP.off_pinned + j] != 0u;
                if !(pin_i && pin_j) {
                    let pi = load_state_vec(base_pos_cur(), i);
                    let pj = load_state_vec(base_pos_cur(), j);
                    let d = pj - pi;
                    let len = length(d);
                    if len >= 1e-12 {
                        let rl = mf[EP.off_edge_len + ei];
                        let ratio = len / rl;
                        var target_len = 0.0;
                        var do_it = true;
                        if ratio < EP.stretch_lo {
                            target_len = rl * EP.stretch_lo;
                        } else if ratio > EP.stretch_hi {
                            target_len = rl * EP.stretch_hi;
                        } else {
                            do_it = false;
                        }
                        if do_it {
                            let corr = d * ((len - target_len) / len);
                            if !pin_i && !pin_j {
                                store_state_vec(base_pos_cur(), i, pi + corr * 0.5);
                                store_state_vec(base_pos_cur(), j, pj - corr * 0.5);
                            } else if !pin_i {
                                store_state_vec(base_pos_cur(), i, pi + corr);
                            } else {
                                store_state_vec(base_pos_cur(), j, pj - corr);
                            }
                        }
                    }
                }
                idx = idx + 256u;
            }
            workgroupBarrier();
            storageBarrier();
        }
    }
}

@compute @workgroup_size(64)
fn cs_finish(@builtin(global_invocation_id) gid: vec3<u32>) {
    let v = gid.x;
    if v >= EP.n {
        return;
    }
    let cur = load_state_vec(base_pos_cur(), v);
    let prev = load_state_vec(base_pos_prev(), v);
    let old_vel = load_state_vec(base_velocity(), v);
    let new_vel = (cur - prev) / EP.dt;
    store_state_vec(base_prev_vel(), v, old_vel);
    store_state_vec(base_velocity(), v, new_vel);
}
