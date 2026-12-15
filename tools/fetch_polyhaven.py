#!/usr/bin/env python3
"""Fetch CC0 3D models from Poly Haven and convert them to one engine .glb each.

Three commands (run from anywhere, paths are resolved from this file):

  python3 -I tools/fetch_polyhaven.py list [filter]
      Candidate models from api.polyhaven.com/assets?t=models: id, name, categories,
      tags, polygon count.

  python3 -I tools/fetch_polyhaven.py fetch <id> [<id>...]
      Download the glTF variant at 1k texture resolution into
      /data/kestrel-scratch/w4-W6/raw/<id>/, plus info.json (name, authors, licence,
      date, URLs, sizes). Files that already exist with the right size are skipped.

  python3 -I tools/fetch_polyhaven.py convert <id> [<id>...]
      Write assets/props/<id>/<id>.glb (geometry plus three embedded PNG textures in
      the engine's layout) and assets/props/<id>/LICENSES.md.

Network use is limited to api.polyhaven.com and the download hosts its responses
point to (dl.polyhaven.org). At most 2 requests per second and 600 MB in total; the
script enforces both. No account, key or login is used.
"""

import datetime
import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

API = "https://api.polyhaven.com"
USER_AGENT = "nocturne-asset-fetch/0.1"
# Downloads land here; set NOCTURNE_FETCH_RAW to keep another task's downloads apart.
RAW_ROOT = os.environ.get("NOCTURNE_FETCH_RAW", "/data/kestrel-scratch/w4-W6/raw")
# R is the workspace root: tools/ lives directly under it.
WORKSPACE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PROPS_DIR = os.path.join(WORKSPACE, "assets", "props")

MIN_INTERVAL_S = 0.55  # 2 requests per second at most
MAX_TOTAL_BYTES = 600 * 1000 * 1000
TEXTURE_LEVEL = "1k"

_last_request = [0.0]
_total_bytes = [0]


# --- network --------------------------------------------------------------------------------------


def _get(url):
    """GET with the project user agent, the rate limit and the total size budget."""
    now = time.monotonic()
    wait = MIN_INTERVAL_S - (now - _last_request[0])
    if wait > 0:
        time.sleep(wait)
    _last_request[0] = time.monotonic()
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(req, timeout=120) as resp:
            body = resp.read()
    except urllib.error.HTTPError as e:
        raise SystemExit(f"HTTP {e.code} for {url}")
    except urllib.error.URLError as e:
        raise SystemExit(f"network error for {url}: {e.reason}")
    _total_bytes[0] += len(body)
    if _total_bytes[0] > MAX_TOTAL_BYTES:
        raise SystemExit(f"download budget exceeded ({_total_bytes[0]} bytes)")
    return body


def api_json(path):
    return json.loads(_get(API + path).decode("utf-8"))


def download(url, path):
    """Download unless the local file already has the size the server reports."""
    size = None
    expected = None
    info = _head_size(url)
    if info is not None:
        expected = info
    if os.path.exists(path) and expected is not None and os.path.getsize(path) == expected:
        print(f"  have {os.path.relpath(path)} ({expected} bytes)")
        return expected, False
    body = _get(url)
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, "wb") as f:
        f.write(body)
    print(f"  got  {os.path.relpath(path)} ({len(body)} bytes)")
    return len(body), True


def _head_size(url):
    """Size the API declares for a URL, so a re-run can skip existing files."""
    return _declared_sizes.get(url)


# Filled by the caller before download(): URL -> size reported by the API.
_declared_sizes = {}


# --- list -----------------------------------------------------------------------------------------


def cmd_list(args):
    flt = args[0].lower() if args else None
    assets = api_json("/assets?t=models")
    rows = []
    for aid, a in sorted(assets.items()):
        cats = a.get("categories") or []
        tags = a.get("tags") or []
        blob = " ".join(cats + tags).lower()
        if flt and flt not in blob and flt not in aid.lower():
            continue
        rows.append(
            {
                "id": aid,
                "name": a.get("name", ""),
                "categories": cats,
                "tags": tags,
                "polycount": a.get("polycount"),
                "dimensions_mm": [round(float(d), 1) for d in (a.get("dimensions") or [])],
            }
        )
    for r in rows:
        dims = " x ".join(f"{d:.0f}" for d in r["dimensions_mm"]) or "?"
        print(
            f"{r['id']:32s} {r['polycount'] or 0:8d} tris  {dims:>22s} mm  "
            f"{','.join(r['categories'])[:44]:44s} | {','.join(r['tags'])[:90]}"
        )
    print(f"# {len(rows)} models" + (f" matching {flt!r}" if flt else ""))


# --- fetch ----------------------------------------------------------------------------------------


def cmd_fetch(ids):
    total = 0
    for aid in ids:
        print(f"fetch {aid}")
        files = api_json(f"/files/{aid}")
        info = api_json(f"/info/{aid}")
        variant = files.get("gltf", {}).get(TEXTURE_LEVEL)
        if not variant:
            print(f"  skip: no glTF variant at {TEXTURE_LEVEL}")
            continue
        dest = os.path.join(RAW_ROOT, aid)
        os.makedirs(dest, exist_ok=True)
        urls = []
        size_total = 0
        # The .gltf names its own binary and textures relative to itself.
        entry = variant["gltf"]
        _declared_sizes[entry["url"]] = entry["size"]
        urls.append((entry["url"], os.path.join(dest, os.path.basename(entry["url"]))))
        for rel, item in (entry.get("include") or {}).items():
            _declared_sizes[item["url"]] = item["size"]
            # Keep the relative layout the .gltf expects (textures/<file>.jpg).
            urls.append((item["url"], os.path.join(dest, rel.replace("/", os.sep))))
        for url, path in urls:
            n, fetched = download(url, path)
            size_total += n
            total += n if fetched else 0
        meta = {
            "id": aid,
            "name": info.get("name"),
            "authors": info.get("authors"),
            "license": info.get("license", "CC0 1.0 (Poly Haven publishes its models as CC0)"),
            "license_note": info.get("license_note"),
            "info_url": f"https://polyhaven.com/a/{aid}",
            "downloaded": datetime.date.today().isoformat(),
            "texture_level": TEXTURE_LEVEL,
            "polycount": info.get("polycount"),
            "dimensions_mm": info.get("dimensions"),
            "files": [
                {"url": u, "path": os.path.relpath(p, dest), "bytes": _declared_sizes.get(u)} for u, p in urls
            ],
            "bytes": size_total,
        }
        with open(os.path.join(dest, "info.json"), "w") as f:
            json.dump(meta, f, indent=1, sort_keys=True)
        print(f"  {aid}: {size_total} bytes, {len(urls)} files")
    print(f"# fetched {total} new bytes (budget 600 MB)")


# --- convert --------------------------------------------------------------------------------------

PNG_SIG = b"\x89PNG\r\n\x1a\n"


def _png_bytes(image):
    import io

    buf = io.BytesIO()
    image.save(buf, format="PNG", optimize=False, compress_level=6)
    return buf.getvalue()


def _load_image(path, want_alpha=False):
    from PIL import Image

    im = Image.open(path)
    if want_alpha and ("A" in im.getbands() or "transparency" in im.info):
        return im.convert("RGBA")
    return im.convert("RGB")


def _role_images(gltf):
    """Which source image the glTF uses for albedo, normal and metallic/roughness/AO."""
    images = gltf.get("images", [])
    textures = gltf.get("textures", [])
    roles = {}
    for mat in gltf.get("materials", []):
        pbr = mat.get("pbrMetallicRoughness") or {}
        pairs = [
            ("albedo", pbr.get("baseColorTexture")),
            ("normal", mat.get("normalTexture")),
            ("mr", pbr.get("metallicRoughnessTexture")),
            ("ao", mat.get("occlusionTexture")),
        ]
        for role, info in pairs:
            if not info or "index" not in info:
                continue
            tex = textures[info["index"]]
            uri = images[tex["source"]].get("uri")
            if uri is None:
                raise SystemExit("image entry has no uri")
            roles.setdefault(role, set()).add(uri)
    return roles


def _normal_channel(green):
    """Mean green minus 127.5 is not enough to tell the conventions apart, so the
    caller decides from the file the glTF references; this only reports the spread."""
    n = len(green)
    mean = sum(green) / max(n, 1)
    return mean


def cmd_convert(ids):
    for aid in ids:
        raw = os.path.join(RAW_ROOT, aid)
        out_dir = os.path.join(PROPS_DIR, aid)
        gltf_path = os.path.join(raw, f"{aid}_{TEXTURE_LEVEL}.gltf")
        if not os.path.exists(gltf_path):
            candidates = sorted(f for f in os.listdir(raw) if f.endswith(".gltf")) if os.path.isdir(raw) else []
            if not candidates:
                raise SystemExit(f"{aid}: no .gltf in {raw}; run fetch {aid} first")
            gltf_path = os.path.join(raw, candidates[0])
        with open(gltf_path) as f:
            gltf = json.load(f)
        with open(os.path.join(raw, "info.json")) as f:
            info = json.load(f)

        roles = _role_images(gltf)
        for role in ("albedo", "normal", "mr"):
            if role not in roles:
                raise SystemExit(f"{aid}: no {role} texture in the source glTF")
        if len(roles["albedo"]) != 1 or len(roles["normal"]) != 1 or len(roles["mr"]) != 1:
            raise SystemExit(f"{aid}: more than one texture per role, not supported by this converter")
        if roles.get("ao") and roles["ao"] != roles["mr"]:
            raise SystemExit(f"{aid}: occlusion and metallicRoughness use different images")

        albedo_uri = next(iter(roles["albedo"]))
        normal_uri = next(iter(roles["normal"]))
        orm_uri = next(iter(roles["mr"]))

        # Poly Haven ships both normal conventions; the glTF references exactly one.
        normal_is_dx = "nor_dx" in normal_uri
        normal_is_gl = "nor_gl" in normal_uri
        if not (normal_is_dx or normal_is_gl):
            raise SystemExit(f"{aid}: cannot tell the normal map convention from {normal_uri!r}")

        uses_alpha = any((m.get("alphaMode") or "OPAQUE") != "OPAQUE" for m in gltf.get("materials", []))
        t0 = time.monotonic()
        albedo = _load_image(os.path.join(raw, albedo_uri), want_alpha=uses_alpha)
        normal = _load_image(os.path.join(raw, normal_uri)).convert("RGB")
        orm = _load_image(os.path.join(raw, orm_uri)).convert("RGB")
        if normal_is_dx:
            # glTF and the engine both want +Y up (OpenGL); DirectX points green down.
            px = normal.load()
            for y in range(normal.height):
                for x in range(normal.width):
                    r, g, b = px[x, y]
                    px[x, y] = (r, 255 - g, b)

        albedo_png = _png_bytes(albedo)
        normal_png = _png_bytes(normal)
        orm_png = _png_bytes(orm)
        print(
            f"convert {aid}: {albedo.width}x{albedo.height} albedo{' RGBA' if uses_alpha else ' RGB'}, "
            f"normal {normal.width}x{normal.height} ({'nor_dx, green flipped' if normal_is_dx else 'nor_gl, kept'}), "
            f"orm {orm.width}x{orm.height}"
        )

        glb, stats = _pack_glb(gltf, [albedo_png, normal_png, orm_png], raw)
        os.makedirs(out_dir, exist_ok=True)
        glb_path = os.path.join(out_dir, f"{aid}.glb")
        with open(glb_path, "wb") as f:
            f.write(glb)
        _write_licence(out_dir, aid, info)
        secs = time.monotonic() - t0
        print(
            f"  wrote {os.path.relpath(glb_path, WORKSPACE)} ({len(glb)} bytes, "
            f"{stats['triangles']} triangles, {stats['vertices']} vertices) in {secs:.2f} s"
        )


def _pack_glb(gltf, pngs, raw_dir):
    """Append the three PNGs to the source binary buffer and rewrite materials/images.

    The result is one GLB whose geometry is the source geometry unchanged (Poly Haven
    models are metres and +Y up) and whose materials point at embedded PNG images.
    """
    buffers = gltf.get("buffers") or []
    if len(buffers) != 1 or "uri" not in buffers[0]:
        raise SystemExit("expected exactly one external .bin buffer")
    bin_path = os.path.join(raw_dir, urllib.parse.unquote(buffers[0]["uri"]))
    with open(bin_path, "rb") as f:
        binary = bytearray(f.read())

    # Append each PNG as its own buffer view; glTF wants 4-byte alignment.
    image_views = []
    for png in pngs:
        while len(binary) % 4:
            binary.append(0)
        offset = len(binary)
        binary.extend(png)
        image_views.append({"buffer": 0, "byteOffset": offset, "byteLength": len(png)})
    views = gltf.setdefault("bufferViews", [])
    first = len(views)
    views.extend(image_views)

    gltf["images"] = [
        {"bufferView": first + 0, "mimeType": "image/png"},
        {"bufferView": first + 1, "mimeType": "image/png"},
        {"bufferView": first + 2, "mimeType": "image/png"},
    ]
    gltf["textures"] = [{"source": 0}, {"source": 1}, {"source": 2}]

    for mat in gltf.get("materials", []):
        pbr = mat.setdefault("pbrMetallicRoughness", {})
        pbr["baseColorTexture"] = {"index": 0}
        pbr["metallicRoughnessTexture"] = {"index": 2}
        # The ORM map carries the real values, so the factors must not scale them.
        pbr["metallicFactor"] = 1.0
        pbr["roughnessFactor"] = 1.0
        mat["normalTexture"] = {"index": 1}
        mat["occlusionTexture"] = {"index": 2}
        mat["emissiveFactor"] = [0.0, 0.0, 0.0]
        mat.pop("emissiveTexture", None)
        # Extension blocks we do not read would still carry factor values the loader
        # ignores; dropping them keeps the material honest.
        mat.pop("extensions", None)
        pbr.pop("baseColorFactor", None)

    gltf.pop("samplers", None)
    gltf["buffers"] = [{"byteLength": len(binary)}]
    for ext in ("extensionsUsed", "extensionsRequired"):
        if ext in gltf:
            gltf[ext] = [e for e in gltf[ext] if e.startswith("KHR_materials_")]
            if not gltf[ext]:
                gltf.pop(ext)
    gltf.pop("_asset_dir", None)

    triangles, vertices = _geometry_counts(gltf)
    text = json.dumps(gltf, separators=(",", ":"), sort_keys=True)
    return _glb_container(text, bytes(binary)), {"triangles": triangles, "vertices": vertices}


def _geometry_counts(gltf):
    """Triangle and vertex totals from the accessors the primitives reference."""
    tris = 0
    verts = 0
    accessors = gltf.get("accessors", [])
    for mesh in gltf.get("meshes", []):
        for prim in mesh.get("primitives", []):
            pos = prim.get("attributes", {}).get("POSITION")
            if pos is None:
                continue
            verts += accessors[pos]["count"]
            if "indices" in prim:
                tris += accessors[prim["indices"]]["count"] // 3
            else:
                tris += accessors[pos]["count"] // 3
    return tris, verts


def _glb_container(text, binary):
    json_bytes = text.encode("utf-8")
    while len(json_bytes) % 4:
        json_bytes += b" "
    bin_bytes = binary
    while len(bin_bytes) % 4:
        bin_bytes += b"\x00"
    total = 12 + 8 + len(json_bytes) + 8 + len(bin_bytes)
    out = bytearray()
    out += (0x46546C67).to_bytes(4, "little")  # "glTF"
    out += (2).to_bytes(4, "little")
    out += total.to_bytes(4, "little")
    out += len(json_bytes).to_bytes(4, "little")
    out += (0x4E4F534A).to_bytes(4, "little")  # JSON
    out += json_bytes
    out += len(bin_bytes).to_bytes(4, "little")
    out += (0x004E4942).to_bytes(4, "little")  # BIN
    out += bin_bytes
    return bytes(out)


def _write_licence(out_dir, aid, info):
    authors = info.get("authors") or {}
    who = ", ".join(sorted(authors.keys())) if authors else "unknown"
    text = (
        f"# {info.get('name') or aid}\n\n"
        f"- Model id: `{aid}`\n"
        f"- Authors: {who}\n"
        f"- Source: https://polyhaven.com/a/{aid}\n"
        f"- Licence: CC0 1.0 (public domain). Poly Haven publishes every model under CC0;\n"
        f"  the licence shown on the asset page applies, no attribution is required.\n"
        f"- Converted from the 1k-texture glTF variant by `tools/fetch_polyhaven.py convert`.\n"
        f"- Geometry: unchanged from the source, metres, +Y up. Textures re-encoded to PNG\n"
        f"  in the engine layout: albedo sRGB, tangent-space normal (+Y up), ORM\n"
        f"  (R occlusion, G roughness, B metallic).\n"
    )
    with open(os.path.join(out_dir, "LICENSES.md"), "w") as f:
        f.write(text)


# --- main -----------------------------------------------------------------------------------------


def main(argv):
    if len(argv) < 2 or argv[1] in ("-h", "--help"):
        print(__doc__)
        return 1 if len(argv) < 2 else 0
    cmd, args = argv[1], argv[2:]
    if cmd == "list":
        cmd_list(args)
    elif cmd == "fetch":
        if not args:
            raise SystemExit("fetch needs at least one model id")
        cmd_fetch(args)
    elif cmd == "convert":
        if not args:
            raise SystemExit("convert needs at least one model id")
        cmd_convert(args)
    else:
        raise SystemExit(f"unknown command {cmd!r}; try list, fetch or convert")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
