#!/usr/bin/env python3
"""Fetch CC0 photogrammetry PBR texture packs from Poly Haven.

Commands (run from anywhere; paths are resolved from this file):

  python3 -I tools/fetch_polyhaven_pbr.py list [filter]
      List texture assets from api.polyhaven.com/assets?t=textures.

  python3 -I tools/fetch_polyhaven_pbr.py fetch [slot ...]
      Download the curated 1k PNG maps (Diffuse, nor_gl, arm) for the urban /
      stone slots into /data/nocturne-scratch/w9-city-b4/pbr/<slot>/ together
      with info.json and CC0 LICENSES.md provenance.

  python3 -I tools/fetch_polyhaven_pbr.py preview
      Build pbr_packs_preview.png (albedo / normal / ORM tiles) from the packs.

  python3 -I tools/fetch_polyhaven_pbr.py all
      fetch + preview.

Network use is limited to api.polyhaven.com and the download hosts its responses
point to (dl.polyhaven.org). At most 2 requests per second and 600 MB in total;
the script enforces both. No account, key or login is used. All Poly Haven
textures are CC0 1.0 (public domain).
"""

import datetime
import json
import os
import sys
import time
import urllib.error
import urllib.request

API = "https://api.polyhaven.com"
USER_AGENT = "nocturne-pbr-fetch/0.1"
ROOT = os.environ.get("NOCTURNE_PBR_ROOT", "/data/nocturne-scratch/w9-city-b4/pbr")
MIN_INTERVAL_S = 0.55  # 2 requests per second at most
MAX_TOTAL_BYTES = 600 * 1000 * 1000
TEXTURE_LEVEL = "1k"

# Curated urban + ancient-stone CC0 photogrammetry packs.
PACKS = [
    ("asphalt", "asphalt_02", "Cracked weathered urban road asphalt"),
    ("sidewalk", "concrete_pavers", "Concrete paving slabs / sidewalk tiles"),
    ("concrete_wall", "concrete_wall_008", "Weathered poured architectural concrete wall"),
    ("dark_metal", "corrugated_iron", "Corrugated / weathered industrial steel cladding"),
    ("stone_cobble", "cobblestone_floor_08", "Ancient weathered stone cobbles for old towns"),
]

MAP_ROLES = [
    ("Diffuse", "albedo"),
    ("nor_gl", "normal"),
    ("arm", "arm"),
]

_last_request = [0.0]
_total_bytes = [0]


def _get(url):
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


def download(url, path, expected_size=None):
    if expected_size is not None and os.path.exists(path) and os.path.getsize(path) == expected_size:
        print(f"  have {os.path.relpath(path)} ({expected_size} bytes)")
        return expected_size, False
    body = _get(url)
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, "wb") as f:
        f.write(body)
    print(f"  got  {os.path.relpath(path)} ({len(body)} bytes)")
    return len(body), True


def cmd_list(args):
    flt = args[0].lower() if args else None
    assets = api_json("/assets?t=textures")
    rows = []
    for aid, a in sorted(assets.items()):
        cats = a.get("categories") or []
        tags = a.get("tags") or []
        blob = " ".join(cats + tags).lower()
        if flt and flt not in blob and flt not in aid.lower() and flt not in aid.lower().split("_"):
            continue
        rows.append((aid, a.get("name", ""), cats, tags))
    for aid, name, cats, tags in rows[:400]:
        print(f"{aid:32s} {name[:28]:28s} {','.join(cats)[:38]:38s} | {','.join(tags)[:80]}")
    print(f"# {len(rows)} textures" + (f" matching {flt!r}" if flt else ""))


def _pick_map_variant(files, role):
    variants = files.get(role) or {}
    level = variants.get(TEXTURE_LEVEL) or {}
    for fmt in ("png", "jpg"):
        entry = level.get(fmt)
        if entry and entry.get("url"):
            return entry
    return None


def cmd_fetch(args):
    wanted = set(args)
    total = 0
    licence_rows = []
    for slot, aid, desc in PACKS:
        if wanted and slot not in wanted and aid not in wanted:
            continue
        print(f"fetch {slot} <- {aid} ({desc})")
        files = api_json(f"/files/{aid}")
        info = api_json(f"/info/{aid}")
        dest = os.path.join(ROOT, slot)
        os.makedirs(dest, exist_ok=True)
        downloaded = []
        size_total = 0
        for role, label in MAP_ROLES:
            entry = _pick_map_variant(files, role)
            if entry is None:
                if role == "arm":
                    # Some assets ship separate AO/Rough/Metal maps instead of ARM.
                    ok = True
                    for sep, sep_label in (("AO", "ao"), ("Rough", "roughness"), ("Metal", "metallic")):
                        sep_entry = _pick_map_variant(files, sep)
                        if sep_entry is None:
                            ok = False
                            break
                        url = sep_entry["url"]
                        name = os.path.basename(url)
                        n, fetched = download(url, os.path.join(dest, name), sep_entry.get("size"))
                        size_total += n
                        total += n if fetched else 0
                        downloaded.append({"role": sep_label, "url": url, "file": name, "bytes": n})
                    if ok:
                        continue
                print(f"  skip: no {role} map at {TEXTURE_LEVEL}")
                continue
            url = entry["url"]
            name = os.path.basename(url)
            n, fetched = download(url, os.path.join(dest, name), entry.get("size"))
            size_total += n
            total += n if fetched else 0
            downloaded.append({"role": label, "polyhaven_map": role, "url": url, "file": name, "bytes": n})

        meta = {
            "slot": slot,
            "id": aid,
            "name": info.get("name") or aid,
            "description": desc,
            "authors": info.get("authors") or {},
            "categories": info.get("categories") or [],
            "tags": info.get("tags") or [],
            "dimensions_mm": info.get("dimensions"),
            "license": "CC0 1.0 Universal (public domain)",
            "info_url": f"https://polyhaven.com/a/{aid}",
            "downloaded": datetime.date.today().isoformat(),
            "texture_level": TEXTURE_LEVEL,
            "files": downloaded,
            "bytes": size_total,
        }
        with open(os.path.join(dest, "info.json"), "w") as f:
            json.dump(meta, f, indent=1, sort_keys=True)
        _write_licence(os.path.join(dest, "LICENSES.md"), slot, aid, desc, info)
        authors = ", ".join(sorted((info.get("authors") or {}).keys())) or "unknown"
        licence_rows.append((slot, aid, info.get("name") or aid, authors, desc))
        print(f"  {slot}: {aid} ({size_total} bytes, {len(downloaded)} maps)")

    if not wanted:
        _write_root_licence(licence_rows)
    print(f"# fetched {total} new bytes (budget 600 MB)")


def _write_licence(path, slot, aid, desc, info):
    authors = info.get("authors") or {}
    who = ", ".join(sorted(authors.keys())) if authors else "unknown"
    text = (
        f"# {info.get('name') or aid} (`{slot}`)\n\n"
        f"- Purpose: {desc}\n"
        f"- Poly Haven texture id: `{aid}`\n"
        f"- Authors: {who}\n"
        f"- Source: https://polyhaven.com/a/{aid}\n"
        f"- Licence: CC0 1.0 Universal (public domain). Poly Haven publishes its\n"
        f"  textures under CC0; no attribution is required.\n"
        f"- Maps: 1024 px PNG Diffuse (albedo), nor_gl (OpenGL +Y normal) and arm\n"
        f"  (R occlusion, G roughness, B metallic), fetched by\n"
        f"  `tools/fetch_polyhaven_pbr.py`.\n"
    )
    with open(path, "w") as f:
        f.write(text)


def _write_root_licence(rows):
    lines = [
        "# Photogrammetry PBR texture packs (CC0 1.0)",
        "",
        "All packs in this directory were downloaded from Poly Haven",
        "(https://polyhaven.com) via `tools/fetch_polyhaven_pbr.py`. Every asset is",
        "CC0 1.0 Universal (public domain); no attribution is required.",
        "",
        "| Slot | Poly Haven id | Name | Authors | Purpose |",
        "|---|---|---|---|---|",
    ]
    for slot, aid, name, authors, desc in rows:
        lines.append(f"| `{slot}` | `{aid}` | {name} | {authors} | {desc} |")
    lines += [
        "",
        "Each pack directory contains `info.json` (download URLs, sizes, authors)",
        "and `LICENSES.md` with the per-asset provenance record.",
        "",
    ]
    with open(os.path.join(ROOT, "LICENSES.md"), "w") as f:
        f.write("\n".join(lines))


def _find_map(directory, role_tokens):
    names = sorted(
        n for n in os.listdir(directory)
        if n.lower().endswith((".png", ".jpg", ".jpeg"))
    )
    for name in names:
        low = name.lower()
        if any(tok in low for tok in role_tokens):
            return os.path.join(directory, name)
    return None


def cmd_preview(args):
    from PIL import Image, ImageDraw, ImageFont

    tile = 360
    pad = 18
    label_h = 54
    cols = 3
    rows = []
    for slot, aid, desc in PACKS:
        d = os.path.join(ROOT, slot)
        if not os.path.isdir(d):
            print(f"skip {slot}: {d} not fetched")
            continue
        images = [
            _find_map(d, ("_diff_", "_color", "_albedo", "diffuse")),
            _find_map(d, ("_nor_gl_", "_normalgl", "_normal", "nor_gl")),
            _find_map(d, ("_arm_", "_orm", "arm", "packed")),
        ]
        rows.append((slot, aid, desc, images))
    if not rows:
        raise SystemExit("no packs found; run fetch first")
    tile_gap = 12
    width = pad * 2 + cols * tile + (cols - 1) * tile_gap
    height = pad + len(rows) * (label_h + tile + tile_gap + 12)
    canvas = Image.new("RGB", (width, height), (14, 15, 18))
    draw = ImageDraw.Draw(canvas)
    font_path = None
    for candidate in (
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ):
        if os.path.exists(candidate):
            font_path = candidate
            break
    try:
        font = ImageFont.truetype(font_path, 20) if font_path else ImageFont.load_default()
    except Exception:
        font = ImageFont.load_default()
    titles = ["ALBEDO (sRGB)", "NORMAL (+Y up)", "ORM / ARM (AO, Rough, Metal)"]
    y = pad
    for slot, aid, desc, images in rows:
        draw.text((pad, y + 4), f"{slot}  <-  {aid}   ({desc})", fill=(240, 242, 248), font=font)
        y += label_h
        for c in range(cols):
            x = pad + c * (tile + tile_gap)
            draw.rectangle([x - 1, y - 1, x + tile, y + tile], outline=(48, 52, 62))
            path = images[c]
            if path is None:
                draw.text((x + 12, y + tile // 2), "missing", fill=(180, 80, 80), font=font)
            else:
                im = Image.open(path).convert("RGB").resize((tile, tile), Image.LANCZOS)
                canvas.paste(im, (x, y))
            # Small column caption inside the tile corner.
            draw.rectangle([x, y, x + 190, y + 26], fill=(10, 11, 14))
            draw.text((x + 6, y + 3), titles[c], fill=(180, 190, 205), font=font)
        y += tile + tile_gap + 12
    out = os.path.join(os.path.dirname(os.path.normpath(ROOT)), "pbr_packs_preview.png")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    canvas.save(out)
    print(f"wrote {out} ({width}x{height})")


def main(argv):
    if len(argv) < 2 or argv[1] in ("-h", "--help"):
        print(__doc__)
        return 0 if len(argv) >= 2 else 1
    cmd, args = argv[1], argv[2:]
    if cmd == "list":
        cmd_list(args)
    elif cmd == "fetch":
        cmd_fetch(args)
    elif cmd == "preview":
        cmd_preview(args)
    elif cmd == "all":
        cmd_fetch([])
        cmd_preview([])
    else:
        raise SystemExit(f"unknown command {cmd!r}; try list, fetch, preview or all")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
