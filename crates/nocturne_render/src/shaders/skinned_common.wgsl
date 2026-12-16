// skinned_common.wgsl: GPU dual-quaternion skinning (DQS) shared by the SKINNED prepass, shadow_depth and
// forward shaders. Group 3 private bindings:
//   prepass/forward: 0 = skin instances, 1 = current bone palette, 2 = previous bone palette.
//   SKINNED_SHADOW : 0 = shadow layer uniform (declared in shadow_depth.wgsl), 1 = skin instances,
//                     2 = current bone palette, 3 = previous bone palette.
// Hemisphere-aligned blend across 4 influences, exact normalization + dual orthogonalization: zero
// candy-wrapper volume collapse, bit-identical rigid position/normal/tangent transforms in every pass.

struct DualQuat {
    real: vec4f, // unit quaternion xyzw
    dual: vec4f, // dual quaternion xyzw
}

struct SkinInstanceData {
    r0: vec4f, r1: vec4f, r2: vec4f,     // rows of the current 3x4 affine world matrix
    p0: vec4f, p1: vec4f, p2: vec4f,     // rows of the previous 3x4 affine world matrix
    tint: vec4f,
    material: u32,
    flags: u32,
    emissive: f32,
    batch_id: u32,
    bone_base: u32,
    bone_count: u32,
    pad0: u32,
    pad1: u32,
}

#ifdef SKINNED_SHADOW
@group(3) @binding(1) var<storage, read> skin_instances: array<SkinInstanceData>;
@group(3) @binding(2) var<storage, read> bones_curr: array<DualQuat>;
@group(3) @binding(3) var<storage, read> bones_prev: array<DualQuat>;
#else
@group(3) @binding(0) var<storage, read> skin_instances: array<SkinInstanceData>;
@group(3) @binding(1) var<storage, read> bones_curr: array<DualQuat>;
@group(3) @binding(2) var<storage, read> bones_prev: array<DualQuat>;
#endif

fn dq_quat_mul(a: vec4f, b: vec4f) -> vec4f {
    let va = a.xyz;
    let vb = b.xyz;
    return vec4f(a.w * vb + b.w * va + cross(va, vb), a.w * b.w - dot(va, vb));
}

fn dq_quat_conj(q: vec4f) -> vec4f {
    return vec4f(-q.xyz, q.w);
}

fn dq_rotate(q: vec4f, v: vec3f) -> vec3f {
    let qv = vec4f(v, 0.0);
    return dq_quat_mul(dq_quat_mul(q, qv), dq_quat_conj(q)).xyz;
}

fn dq_translation(d: DualQuat) -> vec3f {
    // qd = 0.5 * t_quat * qr  =>  t = 2 * qd * conj(qr)
    return 2.0 * dq_quat_mul(d.dual, dq_quat_conj(d.real)).xyz;
}

fn dq_transform_point(d: DualQuat, p: vec3f) -> vec3f {
    return dq_rotate(d.real, p) + dq_translation(d);
}

fn dq_transform_dir(d: DualQuat, v: vec3f) -> vec3f {
    return dq_rotate(d.real, v);
}

fn dq_blend4(q0: DualQuat, q1: DualQuat, q2: DualQuat, q3: DualQuat, w: vec4f) -> DualQuat {
    var re = vec4f(0.0);
    var du = vec4f(0.0);
    let refq = q0.real;
    if (w.x > 0.0) {
        var q = q0;
        if (dot(refq, q.real) < 0.0) { q.real = -q.real; q.dual = -q.dual; }
        re += q.real * w.x;
        du += q.dual * w.x;
    }
    if (w.y > 0.0) {
        var q = q1;
        if (dot(refq, q.real) < 0.0) { q.real = -q.real; q.dual = -q.dual; }
        re += q.real * w.y;
        du += q.dual * w.y;
    }
    if (w.z > 0.0) {
        var q = q2;
        if (dot(refq, q.real) < 0.0) { q.real = -q.real; q.dual = -q.dual; }
        re += q.real * w.z;
        du += q.dual * w.z;
    }
    if (w.w > 0.0) {
        var q = q3;
        if (dot(refq, q.real) < 0.0) { q.real = -q.real; q.dual = -q.dual; }
        re += q.real * w.w;
        du += q.dual * w.w;
    }
    let len = length(re);
    if (len < 1e-6) {
        let rlen = max(length(q0.real), 1e-8);
        let rr = q0.real / rlen;
        let dd = q0.dual / rlen;
        return DualQuat(rr, dd - rr * dot(rr, dd));
    }
    let inv_len = 1.0 / len;
    re *= inv_len;
    du *= inv_len;
    // Remove any dual component along the real axis (exact unit dual quaternion).
    du -= re * dot(re, du);
    return DualQuat(re, du);
}

fn skin_curr(si: SkinInstanceData, joints: vec4u, weights: vec4f) -> DualQuat {
    let c = max(si.bone_count, 1u);
    let b = si.bone_base;
    let q0 = bones_curr[b + min(joints.x, c - 1u)];
    let q1 = bones_curr[b + min(joints.y, c - 1u)];
    let q2 = bones_curr[b + min(joints.z, c - 1u)];
    let q3 = bones_curr[b + min(joints.w, c - 1u)];
    return dq_blend4(q0, q1, q2, q3, weights);
}

fn skin_prev(si: SkinInstanceData, joints: vec4u, weights: vec4f) -> DualQuat {
    let c = max(si.bone_count, 1u);
    let b = si.bone_base;
    let q0 = bones_prev[b + min(joints.x, c - 1u)];
    let q1 = bones_prev[b + min(joints.y, c - 1u)];
    let q2 = bones_prev[b + min(joints.z, c - 1u)];
    let q3 = bones_prev[b + min(joints.w, c - 1u)];
    return dq_blend4(q0, q1, q2, q3, weights);
}

fn skin_inst_pos(si: SkinInstanceData, p: vec3f) -> vec3f {
    let h = vec4f(p, 1.0);
    return vec3f(dot(si.r0, h), dot(si.r1, h), dot(si.r2, h));
}

fn skin_inst_prev_pos(si: SkinInstanceData, p: vec3f) -> vec3f {
    let h = vec4f(p, 1.0);
    return vec3f(dot(si.p0, h), dot(si.p1, h), dot(si.p2, h));
}

fn skin_inst_dir(si: SkinInstanceData, d: vec3f) -> vec3f {
    return vec3f(dot(si.r0.xyz, d), dot(si.r1.xyz, d), dot(si.r2.xyz, d));
}

fn skin_inst_normal(si: SkinInstanceData, n: vec3f) -> vec3f {
    let c0 = vec3f(si.r0.x, si.r1.x, si.r2.x);
    let c1 = vec3f(si.r0.y, si.r1.y, si.r2.y);
    let c2 = vec3f(si.r0.z, si.r1.z, si.r2.z);
    let det = dot(c0, cross(c1, c2));
    let s = select(-1.0, 1.0, det >= 0.0);
    return normalize((cross(c1, c2) * n.x + cross(c2, c0) * n.y + cross(c0, c1) * n.z) * s);
}

fn skin_instance_position(si: SkinInstanceData, curr_local: vec3f, prev_local: vec3f) -> PosOut {
    var o: PosOut;
    let world = skin_inst_pos(si, curr_local);
    let pworld = skin_inst_prev_pos(si, prev_local);
    o.world = world;
    if ((si.flags & FLAG_VIEWMODEL) != 0u) {
        var c = G.vm_view_proj * vec4f(world, 1.0);
        c.z = c.z * 0.1 + c.w * 0.9;
        o.clip = c;
        o.clip_nj = G.vm_view_proj_nj * vec4f(world, 1.0);
        o.prev_clip_nj = G.prev_vm_view_proj_nj * vec4f(pworld, 1.0);
    } else {
        o.clip = G.view_proj * vec4f(world, 1.0);
        o.clip_nj = G.view_proj_nj * vec4f(world, 1.0);
        o.prev_clip_nj = G.prev_view_proj_nj * vec4f(pworld, 1.0);
    }
    return o;
}
