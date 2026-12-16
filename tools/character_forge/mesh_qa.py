"""Automated Blender Mesh QA + glTF 2.0 .glb verifier for Nocturne's hero forge.

`qa_blender_mesh` validates topology, winding, UVs, skin weights and ground
planting directly on the finalized Blender object.  `validate_glb` independently
parses the exported binary glTF exactly the way nocturne_asset::glb does
(accessors, JOINTS_0/WEIGHTS_0, skins, inverse bind matrices, socket nodes and
embedded PNG PBR textures) so export regressions fail before hand-off.
"""

import json
import math
import os
import struct
import bpy
import bmesh
from mathutils import Vector

import bake_pbr


class QAError(AssertionError):
    pass


def _connected_components_bm(bm):
    seen = set()
    comps = []
    for v in bm.verts:
        if v.index in seen:
            continue
        stack = [v]
        comp = []
        seen.add(v.index)
        while stack:
            cur = stack.pop()
            comp.append(cur)
            for e in cur.link_edges:
                o = e.other_vert(cur)
                if o.index not in seen:
                    seen.add(o.index)
                    stack.append(o)
        comps.append(comp)
    return comps


def qa_blender_mesh(obj, bone_names, rigid_vertex_count=None, check_feet=True,
                    feet_tolerance=0.01, min_tris=0, max_tris=10 ** 9):
    """Run full hard-gate mesh QA on a finalized mesh object. Returns a report dict."""
    mesh = obj.data
    bm = bmesh.new()
    bm.from_mesh(mesh)
    bm.verts.ensure_lookup_table()
    bm.edges.ensure_lookup_table()
    bm.faces.ensure_lookup_table()
    for f in bm.faces:
        f.normal_update()

    non_manifold_edges = 0
    boundary_edges = 0
    multi_edges = 0
    wire_edges = 0
    for e in bm.edges:
        n = len(e.link_faces)
        if n != 2:
            non_manifold_edges += 1
            if n == 1:
                boundary_edges += 1
            elif n == 0:
                wire_edges += 1
            else:
                multi_edges += 1

    degenerate_faces = 0
    for f in bm.faces:
        if f.calc_area() < 1e-9:
            degenerate_faces += 1
    loose_verts = sum(1 for v in bm.verts if not v.link_edges)

    # Per-component signed volume to detect inverted normals
    comps = _connected_components_bm(bm)
    inverted_components = 0
    min_signed_volume = 1e9
    for comp in comps:
        comp_set = set(v.index for v in comp)
        vol = 0.0
        for f in bm.faces:
            if f.verts[0].index in comp_set:
                vs = [v.co for v in f.verts]
                for k in range(1, len(vs) - 1):
                    vol += vs[0].dot(vs[k].cross(vs[k + 1])) / 6.0
        if vol < min_signed_volume:
            min_signed_volume = vol
        if vol < -1e-10:
            inverted_components += 1
    comp_count = len(comps)
    bm.free()

    # Triangulated stats
    mesh.calc_loop_triangles()
    tris = len(mesh.loop_triangles)
    degen_tris = 0
    min_tri_area = 1e9
    for t in mesh.loop_triangles:
        a, b, c = (mesh.vertices[i].co for i in t.vertices)
        area = (b - a).cross(c - a).length * 0.5
        if area < min_tri_area:
            min_tri_area = area
        if area < 1e-10:
            degen_tris += 1

    # UV checks
    has_uv = len(mesh.uv_layers) > 0
    bad_uvs = 0
    if has_uv:
        uv_data = mesh.uv_layers[0].data
        for loop_uv in uv_data:
            u, v = loop_uv.uv
            if not (math.isfinite(u) and math.isfinite(v)) or abs(u) > 8.0 or abs(v) > 8.0:
                bad_uvs += 1
    uv_layers = len(mesh.uv_layers)

    # Skin weight checks
    group_names = {g.index: g.name for g in obj.vertex_groups}
    bone_set = set(bone_names)
    weight_sum_bad = 0
    max_influences = 0
    bad_group_refs = 0
    rigid_verts = 0
    max_weight_err = 0.0
    for v in mesh.vertices:
        ws = []
        for ge in v.groups:
            nm = group_names.get(ge.group, '')
            if ge.weight > 1e-6:
                if nm not in bone_set:
                    bad_group_refs += 1
                ws.append((nm, ge.weight))
        if not ws:
            weight_sum_bad += 1
            continue
        total = sum(w for _, w in ws)
        err = abs(total - 1.0)
        if err > max_weight_err:
            max_weight_err = err
        if err > 1e-4:
            weight_sum_bad += 1
        if len(ws) > max_influences:
            max_influences = len(ws)
        if len(ws) == 1 and abs(ws[0][1] - 1.0) < 1e-5:
            rigid_verts += 1

    # Ground planting
    xs = [v.co.x for v in mesh.vertices]
    ys = [v.co.y for v in mesh.vertices]
    zs = [v.co.z for v in mesh.vertices]
    min_z, max_z = min(zs), max(zs)
    min_x, max_x = min(xs), max(xs)
    min_y, max_y = min(ys), max(ys)
    foot_ok = (abs(min_z) <= feet_tolerance) if check_feet else True

    report = {
        'name': obj.name,
        'vertices': len(mesh.vertices),
        'triangles': tris,
        'components': comp_count,
        'non_manifold_edges': non_manifold_edges,
        'boundary_edges': boundary_edges,
        'wire_edges': wire_edges,
        'multi_face_edges': multi_edges,
        'degenerate_faces': degenerate_faces,
        'degenerate_triangles': degen_tris,
        'min_triangle_area': round(min_tri_area, 9),
        'inverted_components': inverted_components,
        'min_signed_volume': round(min_signed_volume, 8),
        'loose_verts': loose_verts,
        'uv_layers': uv_layers,
        'bad_uvs': bad_uvs,
        'weight_sum_bad': weight_sum_bad,
        'max_weight_sum_error': round(max_weight_err, 9),
        'max_influences': max_influences,
        'bad_group_refs': bad_group_refs,
        'rigid_weighted_vertices': rigid_verts,
        'rigid_vertex_count_expected': rigid_vertex_count,
        'bbox': {'min': [round(min_x, 5), round(min_y, 5), round(min_z, 5)],
                 'max': [round(max_x, 5), round(max_y, 5), round(max_z, 5)]},
        'height_m': round(max_z - min_z, 5),
        'min_z': round(min_z, 6),
        'feet_planted': foot_ok,
        'passed': False,
    }
    failures = []
    if non_manifold_edges != 0:
        failures.append(f'{non_manifold_edges} non-manifold edges')
    if degenerate_faces != 0 or degen_tris != 0:
        failures.append(f'{degenerate_faces} degenerate faces / {degen_tris} degenerate tris')
    if inverted_components != 0:
        failures.append(f'{inverted_components} inverted components')
    if loose_verts != 0:
        failures.append(f'{loose_verts} loose vertices')
    if uv_layers < 1:
        failures.append('missing UV layer')
    if bad_uvs != 0:
        failures.append(f'{bad_uvs} UVs outside valid bounds')
    if weight_sum_bad != 0:
        failures.append(f'{weight_sum_bad} vertices with invalid weight sum')
    if max_influences > 4:
        failures.append(f'max influences {max_influences} > 4')
    if bad_group_refs != 0:
        failures.append(f'{bad_group_refs} weights reference unknown bones')
    if not foot_ok:
        failures.append(f'feet not planted: min_z={min_z:.5f}')
    if tris < min_tris or tris > max_tris:
        failures.append(f'triangle budget {tris} outside [{min_tris}, {max_tris}]')
    if rigid_vertex_count is not None and rigid_vertex_count_expected_mismatch(report):
        failures.append(f'rigid vertex count {rigid_verts} != expected {rigid_vertex_count}')
    report['failures'] = failures
    report['passed'] = len(failures) == 0
    return report


def rigid_vertex_count_expected_mismatch(report):
    exp = report.get('rigid_vertex_count_expected')
    return exp is not None and report['rigid_weighted_vertices'] != exp


# ---------------------------------------------------------------- GLB independent verifier


def _read_glb(path):
    with open(path, 'rb') as fh:
        data = fh.read()
    if len(data) < 12:
        raise QAError('glb truncated')
    magic, version, length = struct.unpack('<III', data[:12])
    if magic != 0x46546C67 or version != 2:
        raise QAError('bad glb header')
    if length > len(data):
        raise QAError('glb length exceeds file')
    off = 12
    doc = None
    binary = b''
    while off + 8 <= length:
        clen, ctype = struct.unpack('<II', data[off:off + 8])
        chunk = data[off + 8:off + 8 + clen]
        if ctype == 0x4E4F534A:
            doc = json.loads(chunk.decode('utf-8').rstrip(' \x00'))
        elif ctype == 0x004E4942:
            binary = chunk
        off += 8 + clen
    if off != length or doc is None:
        raise QAError('bad glb chunk layout')
    return doc, binary


_COMP = {5120: ('b', 1), 5121: ('B', 1), 5122: ('h', 2), 5123: ('H', 2), 5125: ('I', 4), 5126: ('f', 4)}
_NCOMP = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4, 'MAT4': 16}


def _read_accessor(doc, binary, idx):
    acc = doc['accessors'][idx]
    ctype = acc['componentType']
    fmt, size = _COMP[ctype]
    ncomp = _NCOMP[acc['type']]
    count = acc['count']
    if 'bufferView' not in acc:
        vals = [0.0] * (count * ncomp)
    else:
        view = doc['bufferViews'][acc['bufferView']]
        voff = view.get('byteOffset', 0)
        vlen = view['byteLength']
        aoff = acc.get('byteOffset', 0)
        if aoff > vlen:
            raise QAError(f'accessor {idx} byteOffset past view')
        stride = view.get('byteStride') or size * ncomp
        base = voff + aoff
        vals = []
        need = base + (count - 1) * stride + size * ncomp if count else base
        if need > len(binary) or voff + vlen > len(binary):
            raise QAError(f'accessor {idx} runs past BIN chunk')
        for i in range(count):
            row = struct.unpack_from('<' + fmt * ncomp, binary, base + i * stride)
            vals.extend(row)
    if acc.get('normalized') and ctype != 5126:
        if ctype == 5121:
            vals = [v / 255.0 for v in vals]
        elif ctype == 5123:
            vals = [v / 65535.0 for v in vals]
        elif ctype == 5120:
            vals = [max(v / 127.0, -1.0) for v in vals]
        elif ctype == 5122:
            vals = [max(v / 32767.0, -1.0) for v in vals]
    return vals, ncomp, count


def _node_matrix(node):
    if 'matrix' in node:
        m = node['matrix']
        # column-major 4x4
        return [[m[c * 4 + r] for c in range(4)] for r in range(4)]
    t = node.get('translation', [0, 0, 0])
    q = node.get('rotation', [0, 0, 0, 1])
    s = node.get('scale', [1, 1, 1])
    x, y, z, w = q
    xx, yy, zz = x * x, y * y, z * z
    xy, xz, yz = x * y, x * z, y * z
    wx, wy, wz = w * x, w * y, w * z
    r = [
        [1 - 2 * (yy + zz), 2 * (xy - wz), 2 * (xz + wy)],
        [2 * (xy + wz), 1 - 2 * (xx + zz), 2 * (yz - wx)],
        [2 * (xz - wy), 2 * (yz + wx), 1 - 2 * (xx + yy)],
    ]
    return [
        [r[0][0] * s[0], r[0][1] * s[1], r[0][2] * s[2], t[0]],
        [r[1][0] * s[0], r[1][1] * s[1], r[1][2] * s[2], t[1]],
        [r[2][0] * s[0], r[2][1] * s[1], r[2][2] * s[2], t[2]],
        [0, 0, 0, 1],
    ]


def _mat_mul(a, b):
    return [[sum(a[r][k] * b[k][c] for k in range(4)) for c in range(4)] for r in range(4)]


def _mat_vec(m, v):
    return [m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2] + m[r][3] for r in range(3)]


def validate_glb(path, expected_sockets=None, expected_min_tris=0, expected_max_tris=10 ** 9,
                 check_feet=False, expect_skin=True):
    """Independent structural + data verification of an exported .glb."""
    doc, binary = _read_glb(path)
    report = {'path': path, 'size_bytes': os.path.getsize(path), 'failures': [], 'warnings': []}
    fails = report['failures']

    nodes = doc.get('nodes', [])
    # parent map + world matrices
    parents = {}
    for i, n in enumerate(nodes):
        for c in n.get('children', []):
            parents[c] = i
    world = {}
    local = {i: _node_matrix(n) for i, n in enumerate(nodes)}

    def world_of(i):
        if i not in world:
            if i in parents:
                world[i] = _mat_mul(world_of(parents[i]), local[i])
            else:
                world[i] = local[i]
        return world[i]

    skins = doc.get('skins', [])
    report['skins'] = len(skins)
    report['joints'] = 0
    report['sockets'] = []
    report['socket_world'] = {}
    sockets_extra = []
    if expect_skin and not skins:
        fails.append('no skins')
    joints_global = []
    for si, skin in enumerate(skins):
        joints = skin.get('joints', [])
        if not joints:
            fails.append(f'skin {si} has no joints')
        joints_global.extend(joints)
        report['joints'] = max(report['joints'], len(joints))
        if 'inverseBindMatrices' in skin:
            ibm, ncomp, cnt = _read_accessor(doc, binary, skin['inverseBindMatrices'])
            if ncomp != 16 or cnt != len(joints):
                fails.append(f'skin {si} inverseBindMatrices count mismatch')
            if any(abs(v - (1.0 if k % 5 == 0 else 0.0)) < 1e-9 for k, v in enumerate(ibm[:0])):
                pass
        else:
            fails.append(f'skin {si} missing inverseBindMatrices')
        joint_set = set(joints)
        for ji, jn in enumerate(joints):
            if jn >= len(nodes):
                fails.append(f'joint node {jn} out of range')
                continue
            node = nodes[jn]
            for c in node.get('children', []):
                child = nodes[c]
                if c not in joint_set:
                    ex = child.get('extras', {})
                    is_sock = bool(ex.get('nocturne_socket'))
                    empty_leaf = 'mesh' not in child and not child.get('children')
                    if is_sock or empty_leaf:
                        nm = node_name = child.get('name', f'node{c}')
                        if isinstance(ex.get('nocturne_socket'), str) and ex.get('nocturne_socket'):
                            nm = ex['nocturne_socket']
                        w = world_of(c)
                        report['sockets'].append({'name': nm, 'node_name': node_name, 'parent_joint': node.get('name', str(jn))})
                        report['socket_world'][nm] = [round(w[0][3], 4), round(w[1][3], 4), round(w[2][3], 4)]
        # extras sockets attached to non-joint descendants are uncommon; also catch them
        for ni, node in enumerate(nodes):
            if 'extras' in node and node['extras'].get('nocturne_socket') and ni not in joint_set:
                w = world_of(ni)
                nm = node.get('name')
                if not any(s['name'] == nm or s['node_name'] == nm for s in report['sockets']):
                    report['sockets'].append({'name': nm, 'node_name': nm, 'parent_joint': nodes[parents[ni]].get('name', '') if ni in parents else None})
                    report['socket_world'][nm] = [round(w[0][3], 4), round(w[1][3], 4), round(w[2][3], 4)]

    socket_names = {s['name'] for s in report['sockets']} | {s['node_name'] for s in report['sockets']}
    if expected_sockets is not None:
        missing = [s for s in expected_sockets if s not in socket_names]
        if missing:
            fails.append(f'missing sockets: {missing}')

    # Materials & textures
    images = doc.get('images', [])
    textures = doc.get('textures', [])
    materials_report = []
    for mi, mat in enumerate(doc.get('materials', [])):
        pbr = mat.get('pbrMetallicRoughness', {})
        mr = {'name': mat.get('name', f'mat{mi}'), 'failures': []}
        for field, container, key in (
            ('albedo', pbr, 'baseColorTexture'),
            ('orm', pbr, 'metallicRoughnessTexture'),
            ('normal', mat, 'normalTexture'),
            ('occlusion', mat, 'occlusionTexture'),
        ):
            info = container.get(key)
            if not info or 'index' not in info:
                mr['failures'].append(f'missing {field} texture')
                continue
            tex = textures[info['index']] if info['index'] < len(textures) else None
            if tex is None or 'source' not in tex:
                mr['failures'].append(f'{field} texture has no source')
                continue
            img = images[tex['source']] if tex['source'] < len(images) else None
            if img is None or 'bufferView' not in img:
                mr['failures'].append(f'{field} image has no embedded bufferView')
                continue
            view = doc['bufferViews'][img['bufferView']]
            off, ln = view.get('byteOffset', 0), view['byteLength']
            png = binary[off:off + ln]
            if len(png) < 26 or png[:8] != b'\x89PNG\r\n\x1a\n':
                mr['failures'].append(f'{field} is not PNG')
                continue
            w, h = struct.unpack('>II', png[16:24])
            mime = img.get('mimeType', '')
            if 'png' not in mime:
                mr['failures'].append(f'{field} mimeType {mime}')
            mr[field] = {'width': w, 'height': h, 'bytes': ln}
            if w not in (1024, 2048) or h not in (1024, 2048):
                mr['failures'].append(f'{field} resolution {w}x{h} not 1024/2048')
        report.setdefault('materials', []).append(mr)
        if mr['failures']:
            fails.extend(f"material {mr['name']}: {f}" for f in mr['failures'])

    # Meshes / primitives
    total_verts = 0
    total_tris = 0
    bbox_min = [1e9, 1e9, 1e9]
    bbox_max = [-1e9, -1e9, -1e9]
    prim_report = []
    warnings = report['warnings']
    for mesh_i, mesh in enumerate(doc.get('meshes', [])):
        for pi, prim in enumerate(mesh.get('primitives', [])):
            if prim.get('mode', 4) != 4:
                fails.append(f'mesh {mesh_i} primitive {pi} is not triangle list')
                continue
            attrs = prim.get('attributes', {})
            for key in ('POSITION', 'NORMAL', 'TEXCOORD_0'):
                if key not in attrs:
                    fails.append(f'mesh {mesh_i} primitive missing {key}')
            if expect_skin:
                for key in ('JOINTS_0', 'WEIGHTS_0'):
                    if key not in attrs:
                        fails.append(f'mesh {mesh_i} primitive missing {key}')
            if 'POSITION' not in attrs:
                continue
            pos, pc, pcount = _read_accessor(doc, binary, attrs['POSITION'])
            total_verts += pcount
            if any(not math.isfinite(v) for v in pos):
                fails.append('non-finite POSITION')
            nrm, nc, ncount = _read_accessor(doc, binary, attrs['NORMAL']) if 'NORMAL' in attrs else ([], 3, 0)
            if ncount != pcount:
                fails.append('normal count mismatch')
            elif any(abs(math.sqrt(v[0] ** 2 + v[1] ** 2 + v[2] ** 2) - 1.0) > 1e-2 for v in zip(nrm[0::3], nrm[1::3], nrm[2::3])):
                warnings.append('non-unit normals')
            uv, uc, ucount = _read_accessor(doc, binary, attrs['TEXCOORD_0']) if 'TEXCOORD_0' in attrs else ([], 2, 0)
            if ucount != pcount:
                fails.append('uv count mismatch')
            elif any(not math.isfinite(x) or abs(x) > 8.0 for x in uv):
                fails.append('uvs outside [-8, 8]')
            if 'indices' in prim:
                idx, _, icount = _read_accessor(doc, binary, prim['indices'])
            else:
                idx = list(range(pcount))
            if icount % 3 != 0:
                fails.append('indices not multiple of 3')
            tris = icount // 3
            total_tris += tris
            degen = 0
            for k in range(0, min(icount, len(idx)) - 2, 3):
                a, b, c = int(idx[k]), int(idx[k + 1]), int(idx[k + 2])
                if a >= pcount or b >= pcount or c >= pcount:
                    fails.append('index out of range')
                    break
                pa = pos[a * 3:a * 3 + 3]
                pb = pos[b * 3:b * 3 + 3]
                pcv = pos[c * 3:c * 3 + 3]
                e1 = [pb[i] - pa[i] for i in range(3)]
                e2 = [pcv[i] - pa[i] for i in range(3)]
                cr = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]]
                area = 0.5 * math.sqrt(cr[0] ** 2 + cr[1] ** 2 + cr[2] ** 2)
                if area < 1e-11:
                    degen += 1
            if degen:
                fails.append(f'{degen} degenerate exported triangles')
            for i in range(pcount):
                p = pos[i * 3:i * 3 + 3]
                for k in range(3):
                    bbox_min[k] = min(bbox_min[k], p[k])
                    bbox_max[k] = max(bbox_max[k], p[k])
            # Skin weights
            if expect_skin and 'JOINTS_0' in attrs and 'WEIGHTS_0' in attrs:
                jt, jc, jcount = _read_accessor(doc, binary, attrs['JOINTS_0'])
                wt, wc, wcount = _read_accessor(doc, binary, attrs['WEIGHTS_0'])
                if jcount != pcount or wcount != pcount:
                    fails.append('JOINTS_0/WEIGHTS_0 count mismatch')
                else:
                    bad_sum = 0
                    max_inf = 0
                    bad_joint = 0
                    max_njoints = max((len(skins[s].get('joints', [])) for s in range(len(skins))), default=0)
                    minsum, maxsum = 9.0, 0.0
                    for i in range(pcount):
                        ws = wt[i * 4:i * 4 + 4]
                        js = jt[i * 4:i * 4 + 4]
                        nz = 0
                        sm = 0.0
                        for k in range(4):
                            if ws[k] > 1e-6:
                                nz += 1
                                sm += ws[k]
                                if int(round(js[k])) >= max_njoints or ws[k] < 0:
                                    bad_joint += 1
                        minsum = min(minsum, sm)
                        maxsum = max(maxsum, sm)
                        if abs(sm - 1.0) > 1e-4:
                            bad_sum += 1
                        max_inf = max(max_inf, nz)
                    prim_report.append({'vertices': pcount, 'triangles': tris, 'max_influences': max_inf,
                                        'weight_sum_bad': bad_sum, 'weight_sum_min': round(minsum, 6),
                                        'weight_sum_max': round(maxsum, 6)})
                    if bad_sum:
                        fails.append(f'{bad_sum} exported vertices with weight sum != 1')
                    if max_inf > 4:
                        fails.append('exported max influences > 4')
                    if bad_joint:
                        fails.append(f'{bad_joint} weights reference invalid joints')
            else:
                prim_report.append({'vertices': pcount, 'triangles': tris})

    report['vertices'] = total_verts
    report['triangles'] = total_tris
    report['primitives'] = prim_report
    report['bbox_gltf_yup'] = {'min': [round(v, 4) for v in bbox_min], 'max': [round(v, 4) for v in bbox_max]}
    if total_tris < expected_min_tris or total_tris > expected_max_tris:
        fails.append(f'triangle budget {total_tris} outside [{expected_min_tris}, {expected_max_tris}]')
    if check_feet:
        if abs(bbox_min[1]) > 0.01:
            fails.append(f'glTF Y-up feet not planted: min_y={bbox_min[1]:.5f}')
    if any('dropped' in w for w in warnings):
        fails.append(f'import warnings: {warnings}')

    if expected_sockets:
        for s in expected_sockets:
            if s in report['socket_world'] and s in (expected_sockets if isinstance(expected_sockets, dict) else {}):
                exp = expected_sockets[s]
                got = report['socket_world'][s]
                if max(abs(got[k] - exp[k]) for k in range(3)) > 0.02:
                    fails.append(f'socket {s} world {got} != expected {exp}')
    report['passed'] = len(fails) == 0
    return report
