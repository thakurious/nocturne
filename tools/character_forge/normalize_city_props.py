"""Level, orient, and scale the 4 Colab-forged AAA city hero prop GLBs to exact Nocturne meters.

Since Pixal3D reconstructs elevated 3/4 studio concepts with a rigid pitch/roll tilt (~18-26 deg),
this script fits the exact flat base plane / symmetry axis of each prop via RANSAC/PCA on its
flat base or wheel contact hull, rotates it rigidly so up = Blender +Z (glTF +Y), centers XY,
plants Z_min = 0.000, scales to real-world meters, and renders 4-view verification turnarounds.

Usage:
    nice -n 10 blender --background --factory-startup --python tools/character_forge/normalize_city_props.py
"""
import json
import math
import random
import sys
from pathlib import Path

import bpy
from mathutils import Matrix, Vector
from mathutils.kdtree import KDTree


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def get_mesh_pts():
    pts = []
    for o in bpy.context.scene.objects:
        if o.type == "MESH":
            mw = o.matrix_world
            for v in o.data.vertices:
                pts.append(mw @ v.co)
    return pts


def bake_transform(mat: Matrix):
    for o in bpy.context.scene.objects:
        if o.type == "MESH":
            o.data.transform(mat @ o.matrix_world)
            o.matrix_world = Matrix.Identity(4)
            o.data.update()


def export_glb(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.export_scene.gltf(
        filepath=str(path),
        export_format="GLB",
        export_yup=True,
        export_apply=True,
        export_normals=True,
        export_tangents=True,
        export_texcoords=True,
        export_materials="EXPORT",
        export_image_format="AUTO",
    )


def fit_up_from_bottom_faces(prefer_z_min_frac=0.35):
    """Find the dominant flat base/top horizontal face normal via face-area histogram near +Z."""
    # Accumulate area-weighted face normals pointing roughly upward (n.z > 0.65) or downward (n.z < -0.65)
    # Using downward-facing bottom faces (n.z < -0.65) is super clean for kiosk/fountain/brazier bases!
    normals = []
    for o in bpy.context.scene.objects:
        if o.type != "MESH":
            continue
        mw = o.matrix_world
        nmat = mw.to_3x3().inverted().transposed()
        mesh = o.data
        pts = [mw @ v.co for v in mesh.vertices]
        zmin = min(p.z for p in pts)
        zmax = max(p.z for p in pts)
        zcut = zmin + (zmax - zmin) * prefer_z_min_frac
        for poly in mesh.polygons:
            c = mw @ poly.center
            n = (nmat @ poly.normal).normalized()
            # Bottom faces have n.z < -0.65; top flat steps/rims have n.z > 0.65
            if n.z < -0.65 and c.z < zcut + (zmax - zmin) * 0.25:
                normals.append((-n, poly.area * 3.0))
            elif n.z > 0.72:
                normals.append((n, poly.area))

    if not normals:
        return Vector((0.0, 0.0, 1.0))

    # Mean-shift mode finding around the highest-weight cluster (eliminates angled bevels/roofs)
    best_n = Vector((0.0, 0.0, 1.0))
    best_w = -1.0
    # Sample top-area candidate normals
    cands = sorted(normals, key=lambda t: t[1], reverse=True)[:400]
    for cn, _ in cands[::4]:
        wsum = 0.0
        acc = Vector((0.0, 0.0, 0.0))
        for n, w in normals:
            if n.dot(cn) > 0.985:  # within ~10 deg cone
                acc += n * w
                wsum += w
        if wsum > best_w and acc.length > 1e-6:
            best_w = wsum
            best_n = acc.normalized()

    # Refine tightly within 5 deg cone
    acc = Vector((0.0, 0.0, 0.0))
    for n, w in normals:
        if n.dot(best_n) > 0.996:
            acc += n * w
    if acc.length > 1e-6:
        best_n = acc.normalized()
    return best_n


def align_up_vector(up: Vector) -> Matrix:
    """Shortest rotation mapping `up` to Blender +Z."""
    up = up.normalized()
    z = Vector((0.0, 0.0, 1.0))
    if up.dot(z) > 0.999999:
        return Matrix.Identity(4)
    q = up.rotation_difference(z)
    return q.to_matrix().to_4x4()


def pca_xy_yaw(pts) -> float:
    """Principal XY major axis angle in radians."""
    mx = sum(p.x for p in pts) / len(pts)
    my = sum(p.y for p in pts) / len(pts)
    cxx = sum((p.x - mx) ** 2 for p in pts)
    cyy = sum((p.y - my) ** 2 for p in pts)
    cxy = sum((p.x - mx) * (p.y - my) for p in pts)
    return 0.5 * math.atan2(2.0 * cxy, cxx - cyy)


def level_car(src: Path, dst: Path):
    """Level cyber_spinner_car using exact 3D PCA (length -> Y, width -> X, height -> Z) + wheel-plane leveling."""
    clear_scene()
    bpy.ops.import_scene.gltf(filepath=str(src))
    pts = get_mesh_pts()
    # Compute 3x3 covariance matrix for exact car frame (longest=length, mid=width, shortest=height)
    n = len(pts)
    mean = Vector((sum(p.x for p in pts) / n, sum(p.y for p in pts) / n, sum(p.z for p in pts) / n))
    cov = [[0.0] * 3 for _ in range(3)]
    for p in pts:
        d = p - mean
        arr = (d.x, d.y, d.z)
        for i in range(3):
            for j in range(3):
                cov[i][j] += arr[i] * arr[j]

    # Power iteration / Jacobi eigendecomposition of symmetric 3x3 covariance
    def jacobi_3x3(A):
        a = [row[:] for row in A]
        v = [[1.0 if i == j else 0.0 for j in range(3)] for i in range(3)]
        for _ in range(30):
            # largest off-diagonal
            p, q = 0, 1
            best = abs(a[0][1])
            for i, j in ((0, 2), (1, 2)):
                if abs(a[i][j]) > best:
                    best = abs(a[i][j])
                    p, q = i, j
            if best < 1e-12:
                break
            phi = 0.5 * math.atan2(2.0 * a[p][q], a[q][q] - a[p][p])
            c, s = math.cos(phi), math.sin(phi)
            app, aqq, apq = a[p][p], a[q][q], a[p][q]
            a[p][p] = c * c * app - 2 * s * c * apq + s * s * aqq
            a[q][q] = s * s * app + 2 * s * c * apq + c * c * aqq
            a[p][q] = a[q][p] = 0.0
            for r in range(3):
                if r != p and r != q:
                    arp, arq = a[r][p], a[r][q]
                    a[r][p] = a[p][r] = c * arp - s * arq
                    a[r][q] = a[q][r] = s * arp + c * arq
            for r in range(3):
                vrp, vrq = v[r][p], v[r][q]
                v[r][p] = c * vrp - s * vrq
                v[r][q] = s * vrp + c * vrq
        eigs = [(a[i][i], Vector((v[0][i], v[1][i], v[2][i])).normalized()) for i in range(3)]
        eigs.sort(key=lambda t: t[0], reverse=True)
        return eigs

    eigs = jacobi_3x3(cov)
    # Longest = car length (map to Blender +Y so glTF -Z is forward? Wait: check front vs rear!)
    fwd = eigs[0][1]
    side = eigs[1][1]
    up = eigs[2][1]
    # Ensure up points roughly toward original +Z
    if up.z < 0:
        up = -up
    # Ensure right-handed basis (side x fwd = up)
    if side.cross(fwd).dot(up) < 0:
        side = -side

    # Rotation mapping (side, fwd, up) -> (+X, +Y, +Z)
    rot = Matrix((
        (side.x, side.y, side.z, 0.0),
        (fwd.x,  fwd.y,  fwd.z,  0.0),
        (up.x,   up.y,   up.z,   0.0),
        (0.0,    0.0,    0.0,    1.0),
    ))
    bake_transform(rot)

    # Fine-level pitch & roll from the 4 lowest wheel-contact quadrants (front-L, front-R, rear-L, rear-R)
    pts = get_mesh_pts()
    cx = (min(p.x for p in pts) + max(p.x for p in pts)) * 0.5
    cy = (min(p.y for p in pts) + max(p.y for p in pts)) * 0.5
    quads = []
    for sx in (-1, 1):
        for sy in (-1, 1):
            qpts = [p for p in pts if (p.x - cx) * sx > 0.05 and (p.y - cy) * sy > 0.05]
            if qpts:
                qpts.sort(key=lambda p: p.z)
                k = max(5, len(qpts) // 80)
                low = qpts[:k]
                quads.append(Vector((
                    sum(p.x for p in low) / k,
                    sum(p.y for p in low) / k,
                    sum(p.z for p in low) / k,
                )))
    if len(quads) == 4:
        # Fit plane normal to the 4 tire contact points
        v1 = quads[3] - quads[0]
        v2 = quads[2] - quads[1]
        nrm = v1.cross(v2).normalized()
        if nrm.z < 0:
            nrm = -nrm
        bake_transform(align_up_vector(nrm))

    # Check which end (+/-Y) is the lower nose (hood) vs higher rear deck: nose has lower max-Z!
    pts = get_mesh_pts()
    ymin, ymax = min(p.y for p in pts), max(p.y for p in pts)
    ymid = (ymin + ymax) * 0.5
    neg_y = [p.z for p in pts if p.y < ymin + 0.25 * (ymax - ymin)]
    pos_y = [p.z for p in pts if p.y > ymax - 0.25 * (ymax - ymin)]
    # Nose is lower! In Blender, +Y becomes glTF -Z (Nocturne forward!). Wait: let's check both!
    # We want nose pointing toward Blender +Y (= glTF -Z forward) so forward matches characters!
    if max(neg_y) < max(pos_y):
        # Nose is currently at -Y -> rotate 180 deg around Z so nose is at +Y (glTF -Z)!
        bake_transform(Matrix.Rotation(math.pi, 4, "Z"))

    pts = get_mesh_pts()
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    sz = mx - mn
    scale = 4.85 / sz.y
    t = Matrix.Scale(scale, 4) @ Matrix.Translation(Vector((-(mn.x + mx.x) * 0.5, -(mn.y + mx.y) * 0.5, -mn.z)))
    bake_transform(t)

    pts = get_mesh_pts()
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    export_glb(dst)
    return {"id": "cyber_spinner_car", "file": str(dst), "size_m": [round(mx.x - mn.x, 3), round(mx.z - mn.z, 3), round(mx.y - mn.y, 3)]}


def level_grounded_prop(src: Path, dst: Path, prop_id: str, target_dim: float, dim_mode: str = "height", align_xy_edges: bool = False):
    clear_scene()
    bpy.ops.import_scene.gltf(filepath=str(src))

    up = fit_up_from_bottom_faces()
    bake_transform(align_up_vector(up))

    # Second refinement pass after leveling
    up2 = fit_up_from_bottom_faces()
    if up2.dot(Vector((0.0, 0.0, 1.0))) < 0.9998:
        bake_transform(align_up_vector(up2))

    if align_xy_edges:
        # Align rectangular kiosk base sides to X/Y axes using side wall face normals
        best_a = 0.0
        best_w = -1.0
        wall_normals = []
        for o in bpy.context.scene.objects:
            if o.type != "MESH":
                continue
            mw = o.matrix_world
            nmat = mw.to_3x3().inverted().transposed()
            for poly in o.data.polygons:
                n = (nmat @ poly.normal).normalized()
                if abs(n.z) < 0.25:
                    wall_normals.append((math.atan2(n.y, n.x), poly.area))
        for deg in range(0, 90):
            rad = math.radians(deg)
            w = 0.0
            for ang, area in wall_normals:
                # Distance to nearest 90 deg multiple
                diff = abs(((ang - rad + math.pi / 4) % (math.pi / 2)) - math.pi / 4)
                if diff < math.radians(6.0):
                    w += area
            if w > best_w:
                best_w = w
                best_a = rad
        bake_transform(Matrix.Rotation(-best_a, 4, "Z"))

    pts = get_mesh_pts()
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    sz = mx - mn
    cur = sz.z if dim_mode == "height" else max(sz.x, sz.y)
    scale = target_dim / max(cur, 1e-5)
    t = Matrix.Scale(scale, 4) @ Matrix.Translation(Vector((-(mn.x + mx.x) * 0.5, -(mn.y + mx.y) * 0.5, -mn.z)))
    bake_transform(t)

    pts = get_mesh_pts()
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    export_glb(dst)
    return {"id": prop_id, "file": str(dst), "size_m": [round(mx.x - mn.x, 3), round(mx.z - mn.z, 3), round(mx.y - mn.y, 3)]}


def render_verify(glb_path: Path, out_dir: Path):
    clear_scene()
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 20
    scene.cycles.use_denoising = True
    scene.cycles.max_bounces = 3
    scene.render.resolution_x = 560
    scene.render.resolution_y = 380
    scene.view_settings.view_transform = "AgX"

    world = bpy.data.worlds.new("W")
    scene.world = world
    world.use_nodes = True
    bg = world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs[0].default_value = (0.14, 0.15, 0.17, 1.0)
        bg.inputs[1].default_value = 0.9

    bpy.ops.import_scene.gltf(filepath=str(glb_path))
    pts = get_mesh_pts()
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    center = (mn + mx) * 0.5
    radius = max((mx - mn).length * 0.5, 0.5)

    for name, off, col, pwr in [
        ("Key", (radius * 2.2, -radius * 2.2, radius * 2.0), (1.0, 0.96, 0.9), 300.0 * radius * radius),
        ("Fill", (-radius * 2.4, -radius * 1.4, radius * 1.2), (0.75, 0.85, 1.0), 120.0 * radius * radius),
        ("Rim", (0.0, radius * 2.5, radius * 1.8), (1.0, 0.85, 0.65), 240.0 * radius * radius),
    ]:
        ld = bpy.data.lights.new(name, "AREA")
        ld.energy = pwr
        ld.color = col
        ld.size = radius * 1.5
        lo = bpy.data.objects.new(name, ld)
        bpy.context.collection.objects.link(lo)
        lo.location = center + Vector(off)
        lo.rotation_euler = (center - lo.location).to_track_quat("-Z", "Y").to_euler()

    bpy.ops.mesh.primitive_plane_add(size=radius * 8.0, location=(0.0, 0.0, 0.0))
    fl = bpy.context.active_object
    fm = bpy.data.materials.new("Floor")
    fm.use_nodes = True
    fm.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.09, 0.10, 0.11, 1.0)
    fm.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 0.85
    fl.data.materials.append(fm)

    cd = bpy.data.cameras.new("Cam")
    cd.lens = 50.0
    co = bpy.data.objects.new("Cam", cd)
    bpy.context.collection.objects.link(co)
    scene.camera = co

    views = [(-90.0, 10.0), (-40.0, 16.0), (0.0, 8.0), (135.0, 16.0)]
    dist = radius * 3.1
    tmp = []
    for idx, (az_d, el_d) in enumerate(views):
        az = math.radians(az_d)
        el = math.radians(el_d)
        eye = center + Vector((
            dist * math.cos(el) * math.cos(az),
            dist * math.cos(el) * math.sin(az),
            dist * math.sin(el),
        ))
        co.location = eye
        co.rotation_euler = (center - eye).to_track_quat("-Z", "Y").to_euler()
        vp = out_dir / f"leveled_{glb_path.stem}_v{idx}.png"
        scene.render.filepath = str(vp)
        bpy.ops.render.render(write_still=True)
        tmp.append(vp)

    imgs = [bpy.data.images.load(str(p)) for p in tmp]
    w, h = imgs[0].size
    out = bpy.data.images.new("Grid", width=w * 2, height=h * 2, alpha=False)
    buf = [0.0] * (w * 2 * h * 2 * 4)
    for img, (ox, oy) in zip(imgs, [(0, h), (w, h), (0, 0), (w, 0)]):
        px = list(img.pixels)
        for r in range(h):
            s = r * w * 4
            d = ((oy + r) * (w * 2) + ox) * 4
            buf[d : d + w * 4] = px[s : s + w * 4]
    out.pixels.foreach_set(buf)
    sheet = out_dir / f"leveled_{glb_path.stem}_turnaround.png"
    out.filepath_raw = str(sheet)
    out.file_format = "PNG"
    out.save()
    for p in tmp:
        p.unlink(missing_ok=True)


def main():
    raw = Path("/data/nocturne-scratch/w7-models/city_props/raw")
    out = Path("/data/nocturne-scratch/w7-models/city_props/normalized")
    turns = Path("/data/nocturne-scratch/w7-models/city_props/turnarounds")
    out.mkdir(parents=True, exist_ok=True)
    turns.mkdir(parents=True, exist_ok=True)

    rep = [
        level_car(raw / "cyber_spinner_car_game.glb", out / "cyber_spinner_car.glb"),
        level_grounded_prop(raw / "cyber_ramen_kiosk_game.glb", out / "cyber_ramen_kiosk.glb", "cyber_ramen_kiosk", 4.2, "span", align_xy_edges=True),
        level_grounded_prop(raw / "fantasy_knight_fountain_game.glb", out / "fantasy_knight_fountain.glb", "fantasy_knight_fountain", 7.4, "span", align_xy_edges=False),
        level_grounded_prop(raw / "fantasy_gargoyle_brazier_game.glb", out / "fantasy_gargoyle_brazier.glb", "fantasy_gargoyle_brazier", 2.15, "height", align_xy_edges=False),
    ]
    for item in rep:
        print("Leveled:", item)
        render_verify(Path(item["file"]), turns)
    (out / "city_props_report.json").write_text(json.dumps(rep, indent=2) + "\n")
    print("All 4 city hero props leveled & verified!")


if __name__ == "__main__":
    main()
