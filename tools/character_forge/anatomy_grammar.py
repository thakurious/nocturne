"""Universal Anatomy Grammar for Nocturne's headless Blender 5.3 hero forge.

Theme-agnostic procedural sculpting utilities: organic anatomical lofting with
periodic cross-section harmonics, Gothic armor shells with Subdivision / Solidify /
Bevel stacks, armature creation, socket empties and normalized smooth / rigid
weight binding.  Genres and creatures are described purely by blueprints read by
the builders; this module only implements the physical grammar.
"""

import bpy
import bmesh
import math
import os
import json
from mathutils import Vector, Matrix, Quaternion

TAU = math.pi * 2.0
RING_SEG_SCALE = 1.0


# ---------------------------------------------------------------- scene helpers

def reset_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    for coll in (bpy.data.meshes, bpy.data.armatures, bpy.data.materials,
                 bpy.data.images, bpy.data.textures, bpy.data.objects):
        for item in list(coll):
            try:
                coll.remove(item)
            except Exception:
                pass
    bpy.context.scene.unit_settings.system = 'METRIC'
    bpy.context.scene.unit_settings.scale_length = 1.0


def ensure_dir(path):
    os.makedirs(path, exist_ok=True)


def load_blueprint(path):
    with open(path, 'r', encoding='utf-8') as fh:
        return json.load(fh)


# ---------------------------------------------------------------- material stubs

_MATERIALS = {}


def get_material(name, base=(0.5, 0.5, 0.5, 1.0), metallic=0.0, roughness=0.6):
    """Create / return a simple Principled material stub (textures wired by render setup)."""
    if name in bpy.data.materials:
        return bpy.data.materials[name]
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes.get('Principled BSDF')
    if bsdf is not None:
        bsdf.inputs['Base Color'].default_value = base
        bsdf.inputs['Metallic'].default_value = metallic
        bsdf.inputs['Roughness'].default_value = roughness
    return mat


def wire_material_textures(mat_name, tex_paths, emissive=None, double_sided=False):
    """Wire generated albedo / normal / ORM PNGs into an existing Principled material.

    Used for the Cycles inspection renders; the glTF exporter is run with
    export_image_format='NONE' and `bake_pbr.embed_textures_in_glb` injects the
    exact PNG bytes into the .glb afterwards.
    """
    mat = bpy.data.materials.get(mat_name)
    if mat is None:
        mat = get_material(mat_name)
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    out = nt.nodes.new('ShaderNodeOutputMaterial')
    out.location = (600, 0)
    bsdf = nt.nodes.new('ShaderNodeBsdfPrincipled')
    bsdf.location = (250, 0)
    nt.links.new(bsdf.outputs['BSDF'], out.inputs['Surface'])
    # Cloth / hide / leather are dielectrics: tame the default 4% dielectric
    # specular so dark fabrics keep their saturation under broad studio rim lights.
    if 'Specular IOR Level' in bsdf.inputs:
        low = mat_name.lower()
        if any(k in low for k in ('cloak', 'cloth', 'wing')):
            spec = 0.035
        elif any(k in low for k in ('plume', 'hide', 'gambeson')):
            spec = 0.10
        else:
            spec = 0.16
        bsdf.inputs['Specular IOR Level'].default_value = spec

    alb = nt.nodes.new('ShaderNodeTexImage')
    alb.location = (-520, 260)
    alb.image = bpy.data.images.load(tex_paths['albedo'], check_existing=True)
    nt.links.new(alb.outputs['Color'], bsdf.inputs['Base Color'])
    if 'Alpha' in alb.outputs and tex_paths.get('alpha'):
        nt.links.new(alb.outputs['Alpha'], bsdf.inputs['Alpha'])

    nrm = nt.nodes.new('ShaderNodeTexImage')
    nrm.location = (-520, -40)
    nrm.image = bpy.data.images.load(tex_paths['normal'], check_existing=True)
    nrm.image.colorspace_settings.name = 'Non-Color'
    nmap = nt.nodes.new('ShaderNodeNormalMap')
    nmap.location = (-160, -40)
    nmap.inputs['Strength'].default_value = 1.0
    nt.links.new(nrm.outputs['Color'], nmap.inputs['Color'])
    nt.links.new(nmap.outputs['Normal'], bsdf.inputs['Normal'])

    orm = nt.nodes.new('ShaderNodeTexImage')
    orm.location = (-520, -340)
    orm.image = bpy.data.images.load(tex_paths['orm'], check_existing=True)
    orm.image.colorspace_settings.name = 'Non-Color'
    sep = nt.nodes.new('ShaderNodeSeparateColor')
    sep.location = (-160, -340)
    nt.links.new(orm.outputs['Color'], sep.inputs['Color'])
    nt.links.new(sep.outputs['Green'], bsdf.inputs['Roughness'])
    nt.links.new(sep.outputs['Blue'], bsdf.inputs['Metallic'])
    if 'Occlusion' in bsdf.inputs:
        nt.links.new(sep.outputs['Red'], bsdf.inputs['Occlusion'])

    if emissive:
        bsdf.inputs['Emission Color'].default_value = (emissive[0], emissive[1], emissive[2], 1.0)
        bsdf.inputs['Emission Strength'].default_value = emissive[3] if len(emissive) > 3 else 1.0

    mat.use_backface_culling = not double_sided
    return mat


# ---------------------------------------------------------------- frames & lofting

def frames_along_path(path, ref_up=(0.0, -1.0, 0.0)):
    """Parallel-transport frames along a polyline. Returns (points, tangents, (axis_a, axis_b) list)."""
    pts = [Vector(p) for p in path]
    n = len(pts)
    tangents = []
    for i in range(n):
        if i == 0:
            t = pts[1] - pts[0]
        elif i == n - 1:
            t = pts[-1] - pts[-2]
        else:
            t = pts[i + 1] - pts[i - 1]
        if t.length < 1e-9:
            t = Vector((0, 0, 1))
        tangents.append(t.normalized())
    up = Vector(ref_up)
    a = up - tangents[0] * up.dot(tangents[0])
    if a.length < 1e-5:
        up = Vector((1, 0, 0))
        a = up - tangents[0] * up.dot(tangents[0])
    a.normalize()
    b = tangents[0].cross(a).normalized()
    frames = [(a, b)]
    for i in range(1, n):
        t0, t1 = tangents[i - 1], tangents[i]
        q = t0.rotation_difference(t1)
        na = q @ frames[-1][0]
        na = na - t1 * na.dot(t1)
        if na.length < 1e-6:
            na = frames[-1][0]
        na.normalize()
        nb = t1.cross(na).normalized()
        frames.append((na, nb))
    return pts, tangents, frames


def _cum_len(path):
    acc = [0.0]
    for i in range(1, len(path)):
        acc.append(acc[-1] + (Vector(path[i]) - Vector(path[i - 1])).length)
    total = acc[-1] if acc[-1] > 1e-9 else 1.0
    return [v / total for v in acc]


def ring_loft(path, ra, rb, segs=12, ref_up=(0.0, -1.0, 0.0), mod=None,
              closed=True, theta_start=0.0, theta_end=None,
              cap_start=True, cap_end=True, cap_bulge_start=0.0, cap_bulge_end=0.0,
              uv_repeat=(1.0, 1.0), twist=0.0, offset_fn=None):
    """Loft a ring sequence along `path`.

    ra / rb are per-ring half axes along frame axis_a (ref_up-ish) and axis_b.
    mod(theta, u, ring_index) -> scalar or (mul_a, mul_b) profile harmonic.
    offset_fn(u, ring_index) -> extra (da, db) centre offset in frame axes.
    Returns dict(verts, faces, face_uvs).
    """
    pts, tangents, frames = frames_along_path(path, ref_up)
    R = len(pts)
    if RING_SEG_SCALE != 1.0:
        segs = max(5 if not closed else 6, int(round(segs * RING_SEG_SCALE)))
    if theta_end is None:
        theta_end = theta_start + TAU
    if closed:
        thetas = [theta_start + (theta_end - theta_start) * j / segs for j in range(segs)]
        cols = segs
    else:
        thetas = [theta_start + (theta_end - theta_start) * j / (segs - 1) for j in range(segs)]
        cols = segs
    vs = _cum_len(pts)

    verts = []
    for i in range(R):
        a, b = frames[i]
        c = pts[i]
        if offset_fn is not None:
            da, db = offset_fn(vs[i], i)
            c = c + a * da + b * db
        u = vs[i]
        ra_i = ra[i] if hasattr(ra, '__len__') else ra
        rb_i = rb[i] if hasattr(rb, '__len__') else rb
        tw = twist * u
        for theta in thetas:
            th = theta + tw
            ma, mb = 1.0, 1.0
            if mod is not None:
                m = mod(th, u, i)
                if isinstance(m, (tuple, list)):
                    ma, mb = m
                else:
                    ma = mb = m
            verts.append(c + a * (ra_i * ma * math.cos(th)) + b * (rb_i * mb * math.sin(th)))

    faces = []
    face_uvs = []
    for i in range(R - 1):
        v0 = vs[i] * uv_repeat[1]
        v1 = vs[i + 1] * uv_repeat[1]
        jmax = cols if closed else cols - 1
        for j in range(jmax):
            j2 = (j + 1) % cols
            u0 = (j / cols) * uv_repeat[0] if closed else (j / (cols - 1)) * uv_repeat[0]
            u1 = ((j + 1) / cols) * uv_repeat[0] if closed else ((j + 1) / (cols - 1)) * uv_repeat[0]
            a0 = i * cols + j
            a1 = i * cols + j2
            b0 = (i + 1) * cols + j
            b1 = (i + 1) * cols + j2
            faces.append((a0, a1, b1, b0))
            face_uvs.append(((u0, v0), (u1, v0), (u1, v1), (u0, v1)))

    def add_cap(ring_i, bulge, flip, tex_center):
        nonlocal verts
        a, b = frames[ring_i]
        t = tangents[ring_i]
        c = pts[ring_i] + t * bulge
        if offset_fn is not None:
            da, db = offset_fn(vs[ring_i], ring_i)
            c = c + a * da + b * db
        ci = len(verts)
        verts.append(c.copy())
        ring_base = ring_i * cols
        cu, cv = tex_center
        for j in range(cols if closed else cols - 1):
            j2 = (j + 1) % cols if closed else j + 1
            th0 = thetas[j]
            th1 = thetas[j2] if j2 < len(thetas) else thetas[0] + TAU
            uv0 = (cu + 0.42 * math.cos(th0) / max(uv_repeat[0], 1.0), cv + 0.42 * math.sin(th0) / max(uv_repeat[1], 1.0))
            uv1 = (cu + 0.42 * math.cos(th1) / max(uv_repeat[0], 1.0), cv + 0.42 * math.sin(th1) / max(uv_repeat[1], 1.0))
            if flip:
                faces.append((ci, ring_base + j2, ring_base + j))
                face_uvs.append(((cu, cv), uv1, uv0))
            else:
                faces.append((ci, ring_base + j, ring_base + j2))
                face_uvs.append(((cu, cv), uv0, uv1))

    if cap_start:
        add_cap(0, -abs(cap_bulge_start), True, (0.5, 0.5))
    if cap_end:
        add_cap(R - 1, abs(cap_bulge_end), False, (0.5, 0.5))

    return {'verts': verts, 'faces': faces, 'face_uvs': face_uvs, 'cols': cols, 'rows': R}


def loft_rings(rings, closed_ring=True, cap_start=True, cap_end=True,
               uv_repeat=(1.0, 1.0), cap_bulge_start=0.0, cap_bulge_end=0.0):
    """Generic loft through explicitly supplied rings (list of list of Vector)."""
    R = len(rings)
    cols = len(rings[0])
    verts = []
    for ring in rings:
        for p in ring:
            verts.append(Vector(p))
    faces = []
    face_uvs = []
    jmax = cols if closed_ring else cols - 1
    for i in range(R - 1):
        v0 = (i / max(R - 1, 1)) * uv_repeat[1]
        v1 = ((i + 1) / max(R - 1, 1)) * uv_repeat[1]
        for j in range(jmax):
            j2 = (j + 1) % cols
            u0 = (j / max(jmax, 1)) * uv_repeat[0]
            u1 = ((j + 1) / max(jmax, 1)) * uv_repeat[0]
            faces.append((i * cols + j, i * cols + j2, (i + 1) * cols + j2, (i + 1) * cols + j))
            face_uvs.append(((u0, v0), (u1, v0), (u1, v1), (u0, v1)))

    def centroid(ring):
        c = Vector((0, 0, 0))
        for p in ring:
            c += Vector(p)
        return c / len(ring)

    if cap_start:
        c0 = centroid(rings[0])
        t0 = (centroid(rings[1]) - c0).normalized() if R > 1 else Vector((0, 0, 1))
        ci = len(verts)
        verts.append(c0 - t0 * abs(cap_bulge_start))
        for j in range(jmax):
            j2 = (j + 1) % cols
            faces.append((ci, j2, j))
            th0, th1 = TAU * j / cols, TAU * (j + 1) / cols
            face_uvs.append(((0.5, 0.5),
                             (0.5 + 0.42 * math.cos(th1), 0.5 + 0.42 * math.sin(th1)),
                             (0.5 + 0.42 * math.cos(th0), 0.5 + 0.42 * math.sin(th0))))
    if cap_end:
        c1 = centroid(rings[-1])
        t1 = (c1 - centroid(rings[-2])).normalized() if R > 1 else Vector((0, 0, 1))
        ci = len(verts)
        verts.append(c1 + t1 * abs(cap_bulge_end))
        base = (R - 1) * cols
        for j in range(jmax):
            j2 = (j + 1) % cols
            faces.append((ci, base + j, base + j2))
            th0, th1 = TAU * j / cols, TAU * (j + 1) / cols
            face_uvs.append(((0.5, 0.5),
                             (0.5 + 0.42 * math.cos(th0), 0.5 + 0.42 * math.sin(th0)),
                             (0.5 + 0.42 * math.cos(th1), 0.5 + 0.42 * math.sin(th1))))
    return {'verts': verts, 'faces': faces, 'face_uvs': face_uvs, 'cols': cols, 'rows': R}


def torus_data(center, axis, radius_a, radius_b, minor_r, major_segs=18, minor_segs=7,
               e1=(1, 0, 0), uv_repeat=(1.0, 1.0), minor_scale=(1.0, 1.0)):
    """Closed torus / elliptical band around `axis` (e1 is the first in-plane axis)."""
    C = Vector(center)
    n = Vector(axis).normalized()
    a1 = Vector(e1)
    a1 = (a1 - n * a1.dot(n))
    if a1.length < 1e-6:
        a1 = Vector((1, 0, 0))
        a1 = (a1 - n * a1.dot(n))
    a1.normalize()
    a2 = n.cross(a1).normalized()
    verts = []
    for i in range(major_segs):
        ph = TAU * i / major_segs
        c = C + a1 * (radius_a * math.cos(ph)) + a2 * (radius_b * math.sin(ph))
        radial = (a1 * (math.cos(ph) * radius_b) + a2 * (math.sin(ph) * radius_a))
        if radial.length < 1e-8:
            radial = a1
        radial.normalize()
        for j in range(minor_segs):
            ps = TAU * j / minor_segs
            p = c + radial * (minor_r * minor_scale[0] * math.cos(ps)) + n * (minor_r * minor_scale[1] * math.sin(ps))
            verts.append(p)
    faces = []
    face_uvs = []
    for i in range(major_segs):
        i2 = (i + 1) % major_segs
        for j in range(minor_segs):
            j2 = (j + 1) % minor_segs
            faces.append((i * minor_segs + j, i2 * minor_segs + j, i2 * minor_segs + j2, i * minor_segs + j2))
            u0 = (i / major_segs) * uv_repeat[0]
            u1 = ((i + 1) / major_segs) * uv_repeat[0]
            v0 = (j / minor_segs) * uv_repeat[1]
            v1 = ((j + 1) / minor_segs) * uv_repeat[1]
            face_uvs.append(((u0, v0), (u1, v0), (u1, v1), (u0, v1)))
    return {'verts': verts, 'faces': faces, 'face_uvs': face_uvs}


def rim_piping_data(loft_data, rim='first', tube_r=0.006, tube_segs=6, taper=0.35,
                    uv_repeat=(0.4, 1.0), inset=None):
    """Raised brass piping tube following the first or last ring of a lofted plate/band."""
    cols = loft_data['cols']
    rows = loft_data['rows']
    base = 0 if rim == 'first' else (rows - 1) * cols
    pts = [Vector(loft_data['verts'][base + j]) for j in range(cols)]
    if inset is not None:
        c = Vector((0, 0, 0))
        for p in pts:
            c += p
        c /= len(pts)
        pts = [p + (c - p) * inset for p in pts]
    radii = [tube_r] * len(pts)
    radii[0] *= taper
    radii[-1] *= taper
    return ring_loft(pts, radii, radii, segs=tube_segs, ref_up=(0, 0, 1), closed=True,
                     cap_start=True, cap_end=True, cap_bulge_start=tube_r * 0.3,
                     cap_bulge_end=tube_r * 0.3, uv_repeat=uv_repeat)


def mirror_data(data):
    verts = [(-v[0], v[1], v[2]) for v in data['verts']]
    faces = [tuple(reversed(f)) for f in data['faces']]
    face_uvs = [tuple(reversed(uv)) for uv in data.get('face_uvs', [])]
    return {'verts': verts, 'faces': faces, 'face_uvs': face_uvs}


def theta_of_dir(path, ref_up, direction):
    """Angle (in ring_loft theta convention) of a world direction at the path's mid frame."""
    pts, tangents, frames = frames_along_path(path, ref_up)
    a, b = frames[len(frames) // 2]
    d = Vector(direction)
    return math.atan2(d.dot(b), d.dot(a))


def sample_path(points, count):
    """Catmull-Rom resample of a control polyline to `count` points."""
    ctrl = [Vector(p) for p in points]
    if len(ctrl) < 2:
        return ctrl
    out = []
    n = len(ctrl)
    for k in range(count):
        t = k / (count - 1) * (n - 1)
        i = min(int(t), n - 2)
        f = t - i
        p0 = ctrl[max(i - 1, 0)]
        p1 = ctrl[i]
        p2 = ctrl[i + 1]
        p3 = ctrl[min(i + 2, n - 1)]
        f2, f3 = f * f, f * f * f
        p = 0.5 * ((2 * p1) + (-p0 + p2) * f + (2 * p0 - 5 * p1 + 4 * p2 - p3) * f2 +
                   (-p0 + 3 * p1 - 3 * p2 + p3) * f3)
        out.append(p)
    return out


def lerp_list(values, count):
    """Resample a numeric list to `count` samples with linear interpolation."""
    if len(values) == 1:
        return [values[0]] * count
    out = []
    for k in range(count):
        t = k / (count - 1) * (len(values) - 1)
        i = min(int(t), len(values) - 2)
        f = t - i
        out.append(values[i] * (1 - f) + values[i + 1] * f)
    return out


def smoothstep(a, b, x):
    if a == b:
        return 0.0 if x < a else 1.0
    t = max(0.0, min(1.0, (x - a) / (b - a)))
    return t * t * (3 - 2 * t)


def wobble(u, seed, freq=3.0, amp=1.0):
    """Deterministic smooth pseudo-noise for gnarled/battle-worn surfaces."""
    return amp * (
        0.55 * math.sin(u * freq * TAU + seed * 1.37) +
        0.30 * math.sin(u * freq * 2.17 * TAU + seed * 2.91) +
        0.15 * math.cos(u * freq * 3.71 * TAU + seed * 0.73)
    )


# ---------------------------------------------------------------- mesh objects & modifiers

def set_uvs(mesh, face_uvs):
    if not face_uvs:
        return
    uv_layer = mesh.uv_layers.new(name='UVMap')
    data = uv_layer.data
    if len(face_uvs) == len(mesh.polygons) and len(data) == len(mesh.loops):
        idx = 0
        for fuv in face_uvs:
            for uv in fuv:
                if idx < len(data):
                    data[idx].uv = (float(uv[0]), float(uv[1]))
                idx += 1
    else:
        # Fallback planar box projection in [-1, 1] range
        for loop in mesh.loops:
            co = mesh.vertices[loop.vertex_index].co
            data[loop.index].uv = (co.x * 0.5 + 0.5, co.z * 0.5 + 0.5)


def obj_from_loft(name, data, mat=None):
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata([tuple(v) for v in data['verts']], [], [tuple(f) for f in data['faces']])
    mesh.update(calc_edges=True)
    set_uvs(mesh, data.get('face_uvs'))
    if mat is not None:
        mesh.materials.append(get_material(mat))
    for poly in mesh.polygons:
        poly.use_smooth = True
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def obj_from_rings(name, rings, mat=None, closed_ring=True, cap_start=True, cap_end=True,
                   uv_repeat=(1.0, 1.0), cap_bulge_start=0.0, cap_bulge_end=0.0):
    data = loft_rings(rings, closed_ring=closed_ring, cap_start=cap_start, cap_end=cap_end,
                      uv_repeat=uv_repeat, cap_bulge_start=cap_bulge_start, cap_bulge_end=cap_bulge_end)
    return obj_from_loft(name, data, mat=mat)


def add_subsurf(obj, levels=1):
    m = obj.modifiers.new('Subsurf', 'SUBSURF')
    m.subdivision_type = 'CATMULL_CLARK'
    m.levels = levels
    m.render_levels = levels
    m.use_limit_surface = True
    return m


def add_solidify(obj, thickness=0.015, offset=0.0):
    m = obj.modifiers.new('Solidify', 'SOLIDIFY')
    m.thickness = thickness
    m.offset = offset
    m.use_even_offset = True
    m.use_rim = True
    m.use_quality_normals = True
    return m


def add_bevel(obj, width=0.004, segments=2, angle_deg=32.0):
    m = obj.modifiers.new('Bevel', 'BEVEL')
    m.width = width
    m.segments = segments
    m.limit_method = 'ANGLE'
    m.angle_limit = math.radians(angle_deg)
    m.miter_outer = 'MITER_ARC'
    return m


def apply_mods(obj):
    dg = bpy.context.evaluated_depsgraph_get()
    dg.update()
    eval_obj = obj.evaluated_get(dg)
    new_mesh = bpy.data.meshes.new_from_object(eval_obj)
    old = obj.data
    obj.modifiers.clear()
    obj.data = new_mesh
    bpy.data.meshes.remove(old)
    new_mesh.update()
    return obj


def signed_volume(obj):
    mesh = obj.data
    mesh.calc_loop_triangles()
    vol = 0.0
    vs = mesh.vertices
    for tri in mesh.loop_triangles:
        a = vs[tri.vertices[0]].co
        b = vs[tri.vertices[1]].co
        c = vs[tri.vertices[2]].co
        vol += a.dot(b.cross(c)) / 6.0
    return vol


def recalc_outward(obj):
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(obj.data)
    bm.free()
    obj.data.update()
    if signed_volume(obj) < 0.0:
        bm = bmesh.new()
        bm.from_mesh(obj.data)
        bmesh.ops.reverse_faces(bm, faces=bm.faces)
        bm.to_mesh(obj.data)
        bm.free()
        obj.data.update()


def finish_shell(obj, subsurf=0, solidify=None, bevel=None, recalc=True):
    """Apply the declared modifier stack in canonical order and fix winding."""
    if subsurf:
        add_subsurf(obj, subsurf)
    if solidify is not None:
        thick = solidify if isinstance(solidify, (int, float)) else solidify[0]
        offset = 0.0 if isinstance(solidify, (int, float)) else solidify[1]
        add_solidify(obj, thick, offset)
    if bevel is not None:
        width = bevel if isinstance(bevel, (int, float)) else bevel[0]
        segs = 1 if isinstance(bevel, (int, float)) else min(1, bevel[1])
        ang = 32.0 if isinstance(bevel, (int, float)) else (bevel[2] if len(bevel) > 2 else 48.0)
        add_bevel(obj, width, segs, max(ang, 48.0))
    if obj.modifiers:
        apply_mods(obj)
    if recalc:
        recalc_outward(obj)
    for poly in obj.data.polygons:
        poly.use_smooth = True
    return obj


# ---------------------------------------------------------------- weights

def seg_dist(p, a, b):
    ab = b - a
    l2 = ab.length_squared
    if l2 < 1e-12:
        return (p - a).length
    t = max(0.0, min(1.0, (p - a).dot(ab) / l2))
    return (p - (a + ab * t)).length


def compute_segment_weights(points, bone_segments, power=3.0, max_inf=4, eps=0.015):
    """Smooth normalized weights from inverse distance to allowed bone segments."""
    out = []
    for p in points:
        pv = Vector(p)
        ds = []
        for name, head, tail in bone_segments:
            ds.append((name, seg_dist(pv, Vector(head), Vector(tail))))
        ds.sort(key=lambda item: item[1])
        ds = ds[:max_inf]
        ws = [(name, 1.0 / ((d + eps) ** power)) for name, d in ds]
        total = sum(w for _, w in ws)
        out.append({name: w / total for name, w in ws})
    return out


def smooth_weights_on_mesh(obj, weights, iterations=2, factor=0.5, allowed=None):
    """Laplacian smoothing of per-vertex weights over mesh edges; prune to max 4 influences."""
    mesh = obj.data
    n = len(mesh.vertices)
    neighbors = [[] for _ in range(n)]
    for e in mesh.edges:
        a, b = e.vertices
        neighbors[a].append(b)
        neighbors[b].append(a)
    cur = [dict(w) for w in weights]
    for _ in range(iterations):
        nxt = []
        for i in range(n):
            acc = {}
            for k, v in cur[i].items():
                acc[k] = acc.get(k, 0.0) + v * (1.0 - factor)
            nb = neighbors[i]
            if nb:
                share = factor / len(nb)
                for j in nb:
                    for k, v in cur[j].items():
                        if allowed is None or k in allowed:
                            acc[k] = acc.get(k, 0.0) + v * share
            items = sorted(acc.items(), key=lambda kv: -kv[1])[:4]
            total = sum(v for _, v in items)
            if total <= 1e-9:
                nxt.append(dict(cur[i]))
            else:
                nxt.append({k: v / total for k, v in items if v / total > 1e-5})
        cur = nxt
    # final normalize after pruning tiny entries
    final = []
    for w in cur:
        items = sorted(w.items(), key=lambda kv: -kv[1])[:4]
        total = sum(v for _, v in items)
        final.append({k: v / total for k, v in items})
    return final


def assign_weights(obj, weight_spec, bone_segments, smooth_iters=2, power=3.0, allowed=None):
    """Bind vertex groups on a finalized mesh object.

    weight_spec: {'mode': 'rigid', 'bone': name} or
                 {'mode': 'smooth', 'bones': [names], 'power': p, 'smooth': iters, 'allowed': [...]}
    bone_segments: dict name -> (head Vector, tail Vector).
    """
    mesh = obj.data
    pts = [v.co.copy() for v in mesh.vertices]
    mode = weight_spec.get('mode', 'rigid')
    if mode == 'rigid':
        bone = weight_spec['bone']
        vg = obj.vertex_groups.get(bone) or obj.vertex_groups.new(name=bone)
        vg.add(list(range(len(pts))), 1.0, 'REPLACE')
    else:
        names = weight_spec['bones']
        segs = []
        for nm in names:
            h, t = bone_segments[nm]
            segs.append((nm, h, t))
        ws = compute_segment_weights(pts, segs, power=weight_spec.get('power', power), max_inf=4)
        iters = weight_spec.get('smooth', smooth_iters)
        if iters:
            ws = smooth_weights_on_mesh(obj, ws, iterations=iters, allowed=set(names))
        # group per bone for fast add
        groups = {}
        for vi, w in enumerate(ws):
            items = sorted(w.items(), key=lambda kv: -kv[1])[:4]
            total = sum(v for _, v in items)
            for k, v in items:
                wn = v / total
                if wn < 1e-4:
                    continue
                groups.setdefault(k, []).append((vi, wn))
        for bone, entries in groups.items():
            vg = obj.vertex_groups.get(bone) or obj.vertex_groups.new(name=bone)
            for vi, wn in entries:
                vg.add([vi], wn, 'REPLACE')


def join_objects(objs, name):
    objs = [o for o in objs if o is not None]
    if not objs:
        return None
    bpy.ops.object.select_all(action='DESELECT')
    for o in objs:
        o.select_set(True)
    bpy.context.view_layer.objects.active = objs[0]
    if len(objs) > 1:
        bpy.ops.object.join()
    res = bpy.context.view_layer.objects.active
    res.name = name
    res.data.name = name + '_mesh'
    return res


# ---------------------------------------------------------------- armature & sockets

def build_armature(name, bones):
    """bones: list of dicts {name, head, tail, parent}."""
    arm_data = bpy.data.armatures.new(name)
    arm_obj = bpy.data.objects.new(name, arm_data)
    bpy.context.scene.collection.objects.link(arm_obj)
    bpy.context.view_layer.objects.active = arm_obj
    arm_obj.select_set(True)
    bpy.ops.object.mode_set(mode='EDIT')
    eb = arm_data.edit_bones
    created = {}
    for spec in bones:
        b = eb.new(spec['name'])
        b.head = Vector(spec['head'])
        b.tail = Vector(spec['tail'])
        b.use_deform = True
        if spec.get('parent'):
            b.parent = created[spec['parent']]
            b.use_connect = False
        created[spec['name']] = b
    bpy.ops.object.mode_set(mode='OBJECT')
    arm_obj.select_set(False)
    return arm_obj


def bind_mesh_to_armature(mesh_obj, arm_obj):
    mod = mesh_obj.modifiers.new('Armature', 'ARMATURE')
    mod.object = arm_obj
    mod.use_vertex_groups = True
    mesh_obj.parent = arm_obj
    return mesh_obj


def add_socket_object(name, parent_bone, arm_obj, world_pos, world_rot=None):
    """Create an Empty child of a joint carrying extras.nocturne_socket = true."""
    emp = bpy.data.objects.new(name, None)
    emp.empty_display_type = 'ARROWS'
    emp.empty_display_size = 0.05
    bpy.context.scene.collection.objects.link(emp)
    emp['nocturne_socket'] = True
    emp.parent = arm_obj
    emp.parent_type = 'BONE'
    emp.parent_bone = parent_bone
    # world matrix: translation + optional euler rotation (radians)
    mat = Matrix.Translation(Vector(world_pos))
    if world_rot is not None:
        from mathutils import Euler
        mat = mat @ Euler(world_rot, 'XYZ').to_matrix().to_4x4()
    bpy.context.view_layer.update()
    emp.matrix_world = mat
    bpy.context.view_layer.update()
    return emp


def mirror_x_points(points):
    return [(-p[0], p[1], p[2]) for p in points]
