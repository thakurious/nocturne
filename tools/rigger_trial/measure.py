#!/usr/bin/env python3
"""Measures one rigged GLB produced by the VoxaGame local auto-rigger.

Usage: nice -n 10 python3 tools/rigger_trial/measure.py <rigged.glb> [--json out.json]
Reads only the rigged GLB (mesh, skeleton, skin weights, inverse bind matrices, animations)
and prints a JSON summary used by docs/wave4/reports/rigger.md.
"""
import json, math, struct, sys
import numpy as np

JOINTS22 = [
    "hips", "spine", "spine1", "spine2", "neck", "head",
    "clavicle_l", "upperarm_l", "lowerarm_l", "hand_l",
    "clavicle_r", "upperarm_r", "lowerarm_r", "hand_r",
    "thigh_l", "calf_l", "foot_l", "toe_l",
    "thigh_r", "calf_r", "foot_r", "toe_r",
]
PARENTS = [-1, 0, 1, 2, 3, 4, 3, 6, 7, 8, 3, 10, 11, 12, 0, 14, 15, 16, 0, 18, 19, 20]
JIDX = {n: i for i, n in enumerate(JOINTS22)}
LEFT_ARM = ["upperarm_l", "lowerarm_l", "hand_l"]
LEFT_LEG = ["thigh_l", "calf_l", "foot_l", "toe_l"]
RIGHT_ARM_ALL = ["clavicle_r", "upperarm_r", "lowerarm_r", "hand_r"]
RIGHT_LEG_ALL = ["thigh_r", "calf_r", "foot_r", "toe_r"]
ALL_ARM = ["clavicle_l", "upperarm_l", "lowerarm_l", "hand_l", "clavicle_r", "upperarm_r", "lowerarm_r", "hand_r"]
ALL_LEG = ["thigh_l", "calf_l", "foot_l", "toe_l", "thigh_r", "calf_r", "foot_r", "toe_r"]


def read_glb(path):
    data = open(path, "rb").read()
    magic, version, length = struct.unpack_from("<III", data, 0)
    assert magic == 0x46546C67, "not a GLB"
    off = 12
    doc = None
    binary = b""
    while off < length:
        clen, ctype = struct.unpack_from("<II", data, off)
        payload = data[off + 8: off + 8 + clen]
        if ctype == 0x4E4F534A:
            doc = json.loads(payload.decode("utf-8"))
        elif ctype == 0x004E4942:
            binary = payload
        off += 8 + clen + ((4 - clen % 4) % 4 if False else 0)
        # chunks are already 4-byte aligned lengths in valid GLB
    return doc, binary


COMP = {5120: np.int8, 5121: np.uint8, 5122: np.int16, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
LANES = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


def accessor(doc, binary, idx):
    acc = doc["accessors"][idx]
    bidx = acc.get("bufferView")
    count = acc["count"]
    lanes = LANES[acc["type"]]
    dtype = np.dtype(COMP[acc["componentType"]])
    if bidx is None:
        arr = np.zeros((count, lanes), dtype=dtype)
    else:
        view = doc["bufferViews"][bidx]
        start = view.get("byteOffset", 0) + acc.get("byteOffset", 0)
        stride = view.get("byteStride", dtype.itemsize * lanes)
        if stride == dtype.itemsize * lanes:
            arr = np.frombuffer(binary, dtype=dtype, count=count * lanes, offset=start).reshape(count, lanes).copy()
        else:
            out = np.zeros((count, lanes), dtype=dtype)
            for i in range(count):
                out[i] = np.frombuffer(binary, dtype=dtype, count=lanes, offset=start + i * stride)
            arr = out
    arr = arr.astype(np.float64)
    if acc.get("normalized"):
        info = np.iinfo(dtype)
        arr = arr / float(info.max)
    return arr


def quat_to_mat(q):
    x, y, z, w = q
    n = math.sqrt(x * x + y * y + z * z + w * w) or 1.0
    x, y, z, w = x / n, y / n, z / n, w / n
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w), 0],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w), 0],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y), 0],
        [0, 0, 0, 1],
    ])


def trs_mat(t, r, s):
    m = quat_to_mat(r)
    m[:3, 0] *= s[0]
    m[:3, 1] *= s[1]
    m[:3, 2] *= s[2]
    m[:3, 3] = t
    return m


def node_local(node, override=None):
    if "matrix" in node:
        return np.array(node["matrix"], dtype=np.float64).reshape((4, 4), order="F")
    t = np.array(node.get("translation", [0, 0, 0]), dtype=np.float64)
    r = np.array(node.get("rotation", [0, 0, 0, 1]), dtype=np.float64)
    s = np.array(node.get("scale", [1, 1, 1]), dtype=np.float64)
    if override:
        if "translation" in override:
            t = np.array(override["translation"], dtype=np.float64)
        if "rotation" in override:
            r = np.array(override["rotation"], dtype=np.float64)
        if "scale" in override:
            s = np.array(override["scale"], dtype=np.float64)
    return trs_mat(t, r, s)


def world_matrices(doc, overrides=None):
    nodes = doc.get("nodes", [])
    n = len(nodes)
    parent = [-1] * n
    for i, nd in enumerate(nodes):
        for c in nd.get("children", []):
            parent[c] = i
    world = [None] * n

    def compute(i):
        if world[i] is not None:
            return world[i]
        ov = overrides.get(i) if overrides else None
        local = node_local(nodes[i], ov)
        if parent[i] >= 0:
            world[i] = compute(parent[i]) @ local
        else:
            world[i] = local
        return world[i]

    for i in range(n):
        compute(i)
    return world, parent


# ---------- point-triangle geometry ----------
def point_triangle_distance(p, tri):
    """Distance from p (3,) to triangles tri (N,3,3) and closest points (N,3)."""
    a = tri[:, 0]
    b = tri[:, 1]
    c = tri[:, 2]
    ab = b - a
    ac = c - a
    ap = p - a
    d1 = np.einsum("ij,ij->i", ab, ap)
    d2 = np.einsum("ij,ij->i", ac, ap)
    bp = p - b
    d3 = np.einsum("ij,ij->i", ab, bp)
    d4 = np.einsum("ij,ij->i", ac, bp)
    cp = p - c
    d5 = np.einsum("ij,ij->i", ab, cp)
    d6 = np.einsum("ij,ij->i", ac, cp)
    va = d3 * d6 - d5 * d4
    vb = d5 * d2 - d1 * d6
    vc = d1 * d4 - d3 * d2

    closest = np.empty_like(a)
    # region A
    m = (d1 <= 0) & (d2 <= 0)
    closest[m] = a[m]
    # region B
    m = (d3 >= 0) & (d4 <= d3)
    closest[m] = b[m]
    # region C
    m = (d6 >= 0) & (d5 <= d6)
    closest[m] = c[m]
    # edge AB
    m = (vc <= 0) & (d1 >= 0) & (d3 <= 0)
    if np.any(m):
        v = d1[m] / np.where((d1[m] - d3[m]) == 0, 1, d1[m] - d3[m])
        closest[m] = a[m] + v[:, None] * ab[m]
    # edge AC
    m = (vb <= 0) & (d2 >= 0) & (d6 <= 0)
    if np.any(m):
        w = d2[m] / np.where((d2[m] - d6[m]) == 0, 1, d2[m] - d6[m])
        closest[m] = a[m] + w[:, None] * ac[m]
    # edge BC
    m = (va <= 0) & ((d4 - d3) >= 0) & ((d5 - d6) >= 0)
    if np.any(m):
        denom = (d4[m] - d3[m]) + (d5[m] - d6[m])
        w = (d4[m] - d3[m]) / np.where(denom == 0, 1, denom)
        closest[m] = b[m] + w[:, None] * (c[m] - b[m])
    # interior
    m = (va > 0) & (vb > 0) & (vc > 0) & ~((d1 <= 0) & (d2 <= 0)) & ~((d3 >= 0) & (d4 <= d3)) & ~((d6 >= 0) & (d5 <= d6))
    if np.any(m):
        denom = va[m] + vb[m] + vc[m]
        denom = np.where(denom == 0, 1, denom)
        v = vb[m] / denom
        w = vc[m] / denom
        closest[m] = a[m] + v[:, None] * ab[m] + w[:, None] * ac[m]
    # some degenerate cases: fill any unset rows with nearest vertex fallback
    unset = ~np.any(np.isfinite(closest), axis=1)
    if np.any(unset):
        da = np.linalg.norm(a[unset] - p, axis=1)
        db = np.linalg.norm(b[unset] - p, axis=1)
        dc = np.linalg.norm(c[unset] - p, axis=1)
        pick = np.argmin(np.stack([da, db, dc], axis=1), axis=1)
        aa = a[unset]; bb = b[unset]; cc = c[unset]
        fallback = np.where((pick == 0)[:, None], aa, np.where((pick == 1)[:, None], bb, cc))
        closest[unset] = fallback
    return np.linalg.norm(closest - p, axis=1), closest


def point_inside_and_distance(p, tri, chunk=60000):
    """Returns (|generalized winding number|, unsigned distance, signed-normal distance).
    The signed-normal distance uses the face normal of the nearest triangle (outward from
    the triangle winding) and is the fallback inside test for open shells."""
    total_w = 0.0
    min_d = np.inf
    signed = np.nan
    best_tri = None
    best_closest = None
    for s in range(0, len(tri), chunk):
        sub = tri[s:s + chunk]
        t = sub - p
        a = t[:, 0]; b = t[:, 1]; c = t[:, 2]
        la = np.linalg.norm(a, axis=1)
        lb = np.linalg.norm(b, axis=1)
        lc = np.linalg.norm(c, axis=1)
        num = np.einsum("ij,ij->i", a, np.cross(b, c))
        den = (la * lb * lc + np.einsum("ij,ij->i", a, b) * lc
               + np.einsum("ij,ij->i", b, c) * la + np.einsum("ij,ij->i", c, a) * lb)
        total_w += np.sum(2.0 * np.arctan2(num, den))
        d, cp = point_triangle_distance(p, sub)
        k = int(np.argmin(d))
        if float(d[k]) < min_d:
            min_d = float(d[k])
            best_tri = sub[k]
            best_closest = cp[k]
    if best_tri is not None:
        n = np.cross(best_tri[1] - best_tri[0], best_tri[2] - best_tri[0])
        nl = np.linalg.norm(n)
        if nl > 1e-15:
            signed = float(np.dot(p - best_closest, n / nl))
    return abs(total_w) / (4.0 * math.pi), min_d, signed


def point_to_polyline_distance(p, pts):
    best = np.inf
    for i in range(len(pts) - 1):
        a = pts[i]; b = pts[i + 1]
        ab = b - a
        den = float(np.dot(ab, ab))
        t = 0.0 if den < 1e-12 else max(0.0, min(1.0, float(np.dot(p - a, ab) / den)))
        d = np.linalg.norm(p - (a + ab * t))
        best = min(best, d)
    return best


def slerp(q0, q1, u):
    q0 = np.array(q0, dtype=np.float64); q1 = np.array(q1, dtype=np.float64)
    d = float(np.dot(q0, q1))
    if d < 0:
        q1 = -q1; d = -d
    if d > 0.9995:
        q = q0 + u * (q1 - q0)
        return q / np.linalg.norm(q)
    th0 = math.acos(max(-1.0, min(1.0, d)))
    s0 = math.sin((1 - u) * th0) / math.sin(th0)
    s1 = math.sin(u * th0) / math.sin(th0)
    return s0 * q0 + s1 * q1


def measure(path):
    doc, binary = read_glb(path)
    nodes = doc["nodes"]
    by_name = {nd.get("name"): i for i, nd in enumerate(nodes)}
    world, parent = world_matrices(doc)
    skin = doc["skins"][0]
    skin_joint_nodes = skin["joints"]
    skin_joint_names = [nodes[n].get("name") for n in skin_joint_nodes]
    assert skin_joint_names == JOINTS22, f"unexpected joint order {skin_joint_names}"
    ibm_flat = accessor(doc, binary, skin["inverseBindMatrices"])
    ibms = [ibm_flat[i].reshape((4, 4), order="F") for i in range(len(JOINTS22))]
    joint_pos = np.array([world[n][:3, 3] for n in skin_joint_nodes], dtype=np.float64)
    name_to_idx = {n: i for i, n in enumerate(JOINTS22)}
    J = {n: joint_pos[name_to_idx[n]] for n in JOINTS22}

    # Mesh: all primitives of the skinned mesh node
    mesh_positions = []
    mesh_indices = []
    mesh_joints = []
    mesh_weights = []
    v_offset = 0
    mesh_node_idx = None
    for i, nd in enumerate(nodes):
        if "mesh" in nd and nd.get("skin") is not None:
            mesh_node_idx = i
            mesh = doc["meshes"][nd["mesh"]]
            for prim in mesh["primitives"]:
                pos = accessor(doc, binary, prim["attributes"]["POSITION"])
                j0 = accessor(doc, binary, prim["attributes"]["JOINTS_0"]).astype(np.int32)
                w0 = accessor(doc, binary, prim["attributes"]["WEIGHTS_0"])
                idx = accessor(doc, binary, prim["indices"]).astype(np.int64).reshape(-1)
                mw = world[i]
                pos_w = pos @ mw[:3, :3].T + mw[:3, 3]
                mesh_positions.append(pos_w)
                mesh_joints.append(j0)
                mesh_weights.append(w0)
                mesh_indices.append(idx.reshape(-1, 3) + v_offset)
                v_offset += len(pos)
    P = np.vstack(mesh_positions)
    T = np.vstack(mesh_indices)
    JO = np.vstack(mesh_joints)
    WE = np.vstack(mesh_weights)
    V = len(P)
    H = float(P[:, 1].max() - P[:, 1].min())
    min_y = float(P[:, 1].min())
    tri_abs = P[T]  # (Ntri, 3 vertices, 3 coordinates)

    out = {
        "file": path, "height_m": round(H, 4), "vertices": int(V), "triangles": int(len(T)),
        "joints": {n: [round(float(x), 4) for x in J[n]] for n in JOINTS22},
    }
    # Position-welded topology (UV/material seams duplicated by the baker are merged here).
    key = np.round(P * 1e5).astype(np.int64)
    _, first_idx, inverse = np.unique(key, axis=0, return_index=True, return_inverse=True)
    order = np.argsort(first_idx)
    sorted_first = first_idx[order]
    remap = np.empty(len(first_idx), dtype=np.int64)
    remap[order] = np.arange(len(first_idx))
    weld_id = remap[inverse]
    Pw = P[sorted_first]
    JOW = JO[sorted_first]
    WEW = WE[sorted_first]
    Tw = weld_id[T]
    Vw = len(Pw)
    e_topo = np.sort(np.vstack([Tw[:, [0, 1]], Tw[:, [1, 2]], Tw[:, [2, 0]]]), axis=1)
    _, topo_counts = np.unique(e_topo, axis=0, return_counts=True)
    closed = bool(np.all(topo_counts == 2))

    # -------- Skeleton checks --------
    skel = {}
    # 1. every joint inside or within 2 cm of surface
    jrows = []
    all_pass_inside = True
    for n in JOINTS22:
        w, d, sd = point_inside_and_distance(J[n], tri_abs)
        if closed:
            inside = w >= 0.5
        else:
            inside = (w >= 0.5) or (np.isfinite(sd) and sd < -1e-6)
        ok = inside or d <= 0.02 + 1e-9
        if not ok:
            all_pass_inside = False
        jrows.append({"joint": n, "winding": round(float(w), 3), "dist_cm": round(d * 100, 2),
                      "signed_normal_cm": None if not np.isfinite(sd) else round(sd * 100, 2),
                      "inside": bool(inside), "pass": bool(ok)})
    skel["joints_inside_or_2cm"] = {"pass": all_pass_inside,
                                   "method": "watertight: generalized winding number >= 0.5; open shell: winding >= 0.5 or nearest-face outward-normal signed distance < 0; else inside if unsigned surface distance <= 2 cm",
                                   "rows": jrows, "failing": [r["joint"] for r in jrows if not r["pass"]]}
    # 2. bilateral mirror symmetry
    sag_x = float(J["hips"][0])
    pairs = [("clavicle_l", "clavicle_r"), ("upperarm_l", "upperarm_r"), ("lowerarm_l", "lowerarm_r"),
             ("hand_l", "hand_r"), ("thigh_l", "thigh_r"), ("calf_l", "calf_r"), ("foot_l", "foot_r"),
             ("toe_l", "toe_r")]
    sym_max = 0.0
    sym_rows = []
    for l, r in pairs:
        m = J[r].copy()
        m[0] = 2 * sag_x - m[0]
        err = float(np.linalg.norm(J[l] - m))
        sym_rows.append({"pair": f"{l}/{r}", "err_pct_H": round(100 * err / H, 3)})
        sym_max = max(sym_max, err)
    skel["mirror_symmetry"] = {"pass": sym_max / H <= 0.02, "worst_pct_H": round(100 * sym_max / H, 3), "rows": sym_rows}
    # 3. limb ratios
    def dist(a, b):
        return float(np.linalg.norm(J[a] - J[b]))
    ratios = {}
    for side in ("l", "r"):
        ua = dist(f"upperarm_{side}", f"lowerarm_{side}")
        fa = dist(f"lowerarm_{side}", f"hand_{side}")
        th = dist(f"thigh_{side}", f"calf_{side}")
        sh = dist(f"calf_{side}", f"foot_{side}")
        ratios[f"upperarm/forearm_{side}"] = round(ua / fa, 3)
        ratios[f"thigh/shin_{side}"] = round(th / sh, 3)
    ratio_pass = all(0.8 <= v <= 1.3 for v in ratios.values())
    skel["limb_ratios"] = {"pass": ratio_pass, "values": ratios}
    # 4. wrist near hand region (position-only: distal 18% of lateral reach per side)
    hand_rows = []
    wrist_pass = True
    sx = sag_x
    ylo, yhi = min_y + 0.25 * H, min_y + 0.92 * H
    for side, sign in (("l", 1.0), ("r", -1.0)):
        lat = sign * (P[:, 0] - sx)
        mask = (lat > 0.10 * H) & (P[:, 1] >= ylo) & (P[:, 1] <= yhi)
        if not np.any(mask):
            mask = (lat > 0.05 * H)
        max_lat = float(np.max(lat[mask]))
        hand_sel = mask & (lat >= 0.82 * max_lat)
        hand_pts = P[hand_sel]
        wrist = J[f"hand_{side}"]
        dmin = float(np.min(np.linalg.norm(hand_pts - wrist, axis=1)))
        centroid = hand_pts.mean(axis=0)
        dcen = float(np.linalg.norm(wrist - centroid))
        ok = dmin <= 0.04 * H
        wrist_pass = wrist_pass and ok
        hand_rows.append({"side": side, "hand_verts": int(len(hand_pts)), "max_lateral_H": round(max_lat / H, 3),
                          "nearest_cm": round(dmin * 100, 2), "nearest_pct_H": round(100 * dmin / H, 2),
                          "centroid_cm": round(dcen * 100, 2), "pass": bool(ok)})
    skel["wrist_to_hand_region"] = {"pass": wrist_pass, "definition": "distal 18% of lateral reach per side; nearest hand vertex", "rows": hand_rows}
    # 5. ankle near floor contact
    floor_mask = P[:, 1] <= min_y + 0.01 * H
    ankle_rows = []
    ankle_pass = True
    for side, sign in (("l", 1.0), ("r", -1.0)):
        fm = floor_mask & ((P[:, 0] - sx) * sign > 0)
        if not np.any(fm):
            fm = floor_mask
        pts = P[fm]
        centroid = pts.mean(axis=0)
        ankle = J[f"foot_{side}"]
        dxz_centroid = float(math.hypot(ankle[0] - centroid[0], ankle[2] - centroid[2]))
        dxz_min = float(np.min(np.hypot(pts[:, 0] - ankle[0], pts[:, 2] - ankle[2])))
        dy = float(ankle[1] - min_y)
        dmin3 = float(np.min(np.linalg.norm(pts - ankle, axis=1)))
        ok = dxz_min <= 0.04 * H
        ankle_pass = ankle_pass and ok
        ankle_rows.append({"side": side, "floor_verts": int(len(pts)), "horizontal_min_cm": round(dxz_min * 100, 2),
                           "horizontal_min_pct_H": round(100 * dxz_min / H, 2),
                           "horizontal_centroid_cm": round(dxz_centroid * 100, 2),
                           "height_cm": round(dy * 100, 2),
                           "nearest_floor_vertex_3d_cm": round(dmin3 * 100, 2), "pass": bool(ok)})
    skel["ankle_to_floor_contact"] = {"pass": ankle_pass, "definition": "horizontal distance from ankle joint to the nearest floor-contact vertex (y <= minY+1%H on that side) <= 4%H; vertical ankle height and 3D distance reported separately", "rows": ankle_rows}
    out["skeleton"] = skel

    # -------- Weights --------
    wsum = WE.sum(axis=1)
    wrows = {
        "max_sum_error": float(np.max(np.abs(wsum - 1.0))),
        "sum_within_1e-4": bool(np.max(np.abs(wsum - 1.0)) <= 1e-4),
        "max_nonzero_influences": int(np.max((WE > 0).sum(axis=1))),
        "at_most_4_influences": bool(np.all((WE > 0).sum(axis=1) <= 4)),
    }
    # duplicate joint with positive weight
    dup = 0
    for v in range(V):
        js = [int(JO[v, k]) for k in range(4) if WE[v, k] > 0]
        if len(set(js)) != len(js):
            dup += 1
    wrows["duplicate_joint_vertices"] = int(dup)
    # position-only bone Voronoi regions from the fitted skeleton
    tails = {}
    children = {i: [] for i in range(len(PARENTS))}
    for i, p in enumerate(PARENTS):
        if p >= 0:
            children[p].append(i)
    for i, n in enumerate(JOINTS22):
        if children[i]:
            tails[i] = joint_pos.mean(axis=0) if False else joint_pos[children[i]].mean(axis=0)
        elif PARENTS[i] >= 0:
            d = joint_pos[i] - joint_pos[PARENTS[i]]
            tails[i] = joint_pos[i] + 0.45 * d
        else:
            tails[i] = joint_pos[i] + np.array([0, 0.1, 0])
    # distance from each vertex to each bone segment (V x 22)
    seg_dist = np.empty((V, 22), dtype=np.float32)
    for j in range(22):
        a = joint_pos[j]; b = tails[j]
        ab = b - a
        den = max(1e-12, float(np.dot(ab, ab)))
        t = np.clip(((P - a) @ ab) / den, 0.0, 1.0)
        proj = a + t[:, None] * ab
        seg_dist[:, j] = np.linalg.norm(P - proj, axis=1)
    region_joint = np.argmin(seg_dist, axis=1)
    strongest = JO[np.arange(V), np.argmax(WE, axis=1)]

    def idxs(names):
        return [JIDX[n] for n in names]

    def bleed(region_names, bad_names, label):
        reg = np.isin(region_joint, idxs(region_names))
        bad = np.isin(JO, idxs(bad_names)) & (WE > 0.01)
        cnt = int(np.sum(reg & np.any(bad, axis=1)))
        tot = int(np.sum(reg))
        return {"region": label, "verts": tot, "bad_verts": cnt, "share": round(cnt / tot, 5) if tot else None}

    wrows["cross_bleeding"] = [
        bleed(LEFT_ARM, RIGHT_ARM_ALL + ALL_LEG, "left_arm -> right_side_or_any_leg"),
        bleed(RIGHT_ARM_ALL[:0] + ["upperarm_r", "lowerarm_r", "hand_r"], ALL_ARM[:0] + ["upperarm_l", "lowerarm_l", "hand_l"] + ALL_LEG, "right_arm -> left_side_or_any_leg"),
        bleed(["upperarm_l", "lowerarm_l", "hand_l"], ["upperarm_r", "lowerarm_r", "hand_r"], "left_arm -> right_arm_only"),
        bleed(LEFT_LEG, ALL_ARM, "left_leg -> any_arm"),
        bleed(LEFT_LEG, RIGHT_LEG_ALL, "left_leg -> right_leg"),
        bleed(["thigh_r", "calf_r", "foot_r", "toe_r"], ALL_ARM, "right_leg -> any_arm"),
    ]
    seg_rows = []
    for n in ["upperarm_l", "lowerarm_l", "hand_l", "upperarm_r", "lowerarm_r", "hand_r",
              "thigh_l", "calf_l", "foot_l", "toe_l", "thigh_r", "calf_r", "foot_r", "toe_r"]:
        reg = region_joint == JIDX[n]
        tot = int(np.sum(reg))
        ok = int(np.sum(reg & (strongest == JIDX[n])))
        seg_rows.append({"segment": n, "verts": tot, "strongest_correct_share": round(ok / tot, 4) if tot else None})
    wrows["limb_segment_strongest_joint"] = seg_rows
    wrows["limb_segment_min_share"] = min(r["strongest_correct_share"] for r in seg_rows if r["strongest_correct_share"] is not None)
    out["weights"] = wrows

    # -------- Deformation (LBS with own numpy code) --------
    anims = {a.get("name"): a for a in doc.get("animations", [])}

    def anim_frame(name, selector):
        anim = anims[name]
        channels = anim["channels"]
        samplers = anim["samplers"]
        time_accs = {}
        for ch in channels:
            sm = samplers[ch["sampler"]]
            time_accs[ch["sampler"]] = accessor(doc, binary, sm["input"]).reshape(-1)
        # all channels share one time accessor built by the baker
        times = next(iter(time_accs.values()))
        nframes = len(times)
        if selector == "mid":
            f = (nframes - 1) // 2
        elif selector == "top":
            # evaluate hips world Y across frames via translation track
            trans_channels = [(ch["target"]["node"], accessor(doc, binary, samplers[ch["sampler"]]["output"]))
                              for ch in channels if ch["target"]["path"] == "translation"]
            best_f, best_y = 0, -1e18
            for f in range(nframes):
                ov = {node: {"translation": vals[f]} for node, vals in trans_channels}
                wm, _ = world_matrices(doc, ov)
                y = wm[skin_joint_nodes[JIDX["hips"]]][1, 3]
                if y > best_y:
                    best_y, best_f = y, f
            f = best_f
        elif selector == "impact":
            # authored impact peak of heavy_attack at p = 0.44 of duration
            dur = float(times[-1])
            target_t = 0.44 * dur
            f = int(np.argmin(np.abs(times - target_t)))
        t = float(times[f])
        ov = {}
        for ch in channels:
            sm = samplers[ch["sampler"]]
            path = ch["target"]["path"]
            node = ch["target"]["node"]
            if path == "rotation":
                vals = accessor(doc, binary, sm["output"])
                q = vals[f]
                # glTF LINEAR rotation: normalize (exact keyframe)
                q = q / np.linalg.norm(q)
                ov.setdefault(node, {})["rotation"] = q
            elif path == "translation":
                vals = accessor(doc, binary, sm["output"])
                ov.setdefault(node, {})["translation"] = vals[f]
        wm, _ = world_matrices(doc, ov)
        return f, t, nframes, dur if selector == "impact" else float(times[-1]), wm

    # unique edges on the position-welded surface
    edges = np.unique(e_topo, axis=0)
    rest_len = np.linalg.norm(Pw[edges[:, 0]] - Pw[edges[:, 1]], axis=1)
    adj_pairs = np.vstack([edges, edges[:, ::-1]])

    def tri_volume(pos, tri):
        a = pos[tri[:, 0]]; b = pos[tri[:, 1]]; c = pos[tri[:, 2]]
        return float(np.sum(np.einsum("ij,ij->i", a, np.cross(b, c))) / 6.0)

    rest_vol = tri_volume(Pw, Tw) if closed else None
    rest_edge_mean = rest_len.mean()
    # rest-geometry spike baseline (worst 5 distances to neighbour mean at rest)
    sums0 = np.zeros_like(Pw); cnts0 = np.zeros(Vw)
    np.add.at(sums0, adj_pairs[:, 0], Pw[adj_pairs[:, 1]])
    np.add.at(cnts0, adj_pairs[:, 0], 1.0)
    spike0 = np.linalg.norm(Pw - sums0 / np.maximum(cnts0[:, None], 1.0), axis=1) * 100.0
    rest_spikes = [round(float(x), 2) for x in np.sort(spike0)[::-1][:5]]

    deform = {}
    for clip, selector in (("walk", "mid"), ("jump", "top"), ("heavy_attack", "impact")):
        if clip not in anims:
            deform[clip] = {"missing": True}
            continue
        f, t, nframes, dur, wm = anim_frame(clip, selector)
        mats = [wm[skin_joint_nodes[j]] @ ibms[j] for j in range(22)]
        Ppose = np.zeros_like(Pw)
        for j in range(22):
            mask = (JOW == j)
            if not np.any(mask):
                continue
            wj = np.where(mask, WEW, 0.0).sum(axis=1)
            m = mats[j]
            pj = Pw @ m[:3, :3].T + m[:3, 3]
            Ppose += wj[:, None] * pj
        posed_len = np.linalg.norm(Ppose[edges[:, 0]] - Ppose[edges[:, 1]], axis=1)
        ratio = posed_len / np.maximum(rest_len, 1e-12)
        stretch_share = float(np.mean((ratio > 1.6) | (ratio < 0.5)))
        vol_pct = None
        if closed:
            vol = tri_volume(Ppose, Tw)
            vol_pct = abs(vol - rest_vol) / abs(rest_vol) * 100.0 if abs(rest_vol) > 1e-12 else None
        # spikes: distance from mean of neighbours
        sums = np.zeros_like(Ppose)
        cnts = np.zeros(Vw)
        np.add.at(sums, adj_pairs[:, 0], Ppose[adj_pairs[:, 1]])
        np.add.at(cnts, adj_pairs[:, 0], 1.0)
        mean_nb = sums / np.maximum(cnts[:, None], 1.0)
        spike = np.linalg.norm(Ppose - mean_nb, axis=1) * 100.0  # cm
        top_idx = np.argsort(spike)[::-1][:5]
        deform[clip] = {
            "frame": int(f), "time_s": round(t, 4), "frames": int(nframes), "duration_s": round(dur, 4),
            "stretch_over_1.6_or_under_0.5_share": round(stretch_share, 5),
            "stretch_pass": bool(stretch_share <= 0.01) if False else None,
            "volume_change_pct": None if vol_pct is None else round(vol_pct, 3),
            "closed_mesh": closed,
            "worst5_spikes_cm": [round(float(spike[i]), 2) for i in top_idx],
            "worst5_vertex_indices": [int(i) for i in top_idx],
            "max_edge_ratio": round(float(ratio.max()), 3),
            "min_edge_ratio": round(float(ratio.min()), 3),
        }
    out["deformation"] = {"closed_mesh": closed, "welded_vertices": int(Vw), "welded_triangles": int(len(Tw)), "edge_count": int(len(edges)), "rest_volume_m3": round(rest_vol, 5) if rest_vol is not None else None, "rest_worst5_spikes_cm": rest_spikes, "poses": deform}
    return out


if __name__ == "__main__":
    if len(sys.argv) < 2:
        print("usage: measure.py <rigged.glb> [--json out.json]")
        sys.exit(2)
    res = measure(sys.argv[1])
    text = json.dumps(res, indent=1)
    if "--json" in sys.argv:
        open(sys.argv[sys.argv.index("--json") + 1], "w").write(text)
    print(json.dumps(res))
