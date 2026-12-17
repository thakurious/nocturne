#!/usr/bin/env python3
"""Generate crisp 2048x2048 cyberpunk signage and street-marking atlases.

Outputs (default /data/nocturne-scratch/w9-city-b4/signage/):
  cyber_signage_albedo.png    4x4 grid of 512 px sign panels (sRGB backing + tubes)
  cyber_signage_emissive.png  saturated neon lettering/graphics on black
  cyber_signage_orm.png       R AO, G roughness, B metallic, A height
  street_markings_albedo.png  RGBA 4x4 road-marking / cover decal atlas
  street_markings_orm.png     RGBA ORM for the road-marking atlas
  signage_atlas_preview.png   2048x2560 visual preview (signs + road markings)
  street_markings_preview.png 2048x2048 road markings over asphalt
  atlas_info.json             slot names + emissive tint hints

Uses installed system fonts (Noto Sans CJK JP / Liberation Sans) with PIL.
Deterministic: fixed seed, no network, no accounts.
"""

import json
import math
import os
import random
import sys

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

OUT = os.environ.get("NOCTURNE_SIGNAGE_OUT", "/data/nocturne-scratch/w9-city-b4/signage")
SIZE = 2048
GRID = 4
CELL = SIZE // GRID

FONT_CJK_BLACK = "/usr/share/fonts/noto-cjk/NotoSansCJK-Black.ttc"
FONT_CJK_BOLD = "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc"
FONT_LATIN_BOLD = "/usr/share/fonts/liberation/LiberationSans-Bold.ttf"

# Saturated neon palettes (never pure white: keep colour in the core).
CYAN = (0, 232, 255)
BLUE = (38, 140, 255)
MAGENTA = (255, 28, 170)
PINK = (255, 76, 125)
AMBER = (255, 168, 28)
GOLD = (255, 205, 64)
CORAL = (255, 72, 42)
RED = (255, 36, 48)
MINT = (42, 255, 170)
GREEN = (64, 232, 110)

PALETTES = [
    # slot, title, subtitle, jp, primary, secondary, bg, motif
    ("NEXUS", "HELIX DYNAMICS", "ネクサス", CYAN, BLUE, (12, 18, 26), "hex"),
    ("RAMEN 99", "HOT BROTH 24H", "ラーメン", AMBER, CORAL, (24, 14, 12), "ramen"),
    ("CLINIC", "NO INSURANCE NEEDED", "診療所", MINT, RED, (10, 22, 20), "clinic"),
    ("OPTICS", "SEE BEYOND", "光学", MAGENTA, CYAN, (20, 10, 28), "eye"),
    ("TRANSIT", "LINE 7 NIGHT LOOP", "電鉄", CYAN, GOLD, (10, 18, 30), "transit"),
    ("CYBERWARE", "UPGRADE YOURSELF", "電脳", GOLD, CORAL, (22, 18, 8), "chip"),
    ("NIGHT MARKET", "STREET FOOD ALLEY", "夜市", AMBER, PINK, (22, 12, 14), "lantern"),
    ("SYNTH", "AUDIO & DATA", "合成", MAGENTA, CYAN, (14, 10, 24), "wave"),
    ("HOTEL", "VACANCY / 367 ROOMS", "ホテル", GOLD, BLUE, (10, 16, 24), "hotel"),
    ("KOWLOON", "FREE TRADE ZONE", "九龍", CORAL, CYAN, (24, 12, 12), "seal"),
    ("PHARMACY", "GENERIC & IMPLANT MEDS", "薬局", GREEN, MINT, (10, 22, 14), "pharmacy"),
    ("REPAIR", "BODY & MACHINE", "修理", AMBER, CYAN, (20, 16, 12), "gear"),
    ("ORBITAL", "LOW EARTH FREIGHT", "軌道", BLUE, GOLD, (10, 16, 28), "orbit"),
    ("DATA//NET", "ENCRYPTED ACCESS", "情報", CYAN, MAGENTA, (8, 18, 22), "data"),
    ("BAR", "SAKE & SYNTH", "酒場", RED, AMBER, (18, 10, 12), "bar"),
    ("OPEN", "24 HOURS", "営業中", RED, CYAN, (18, 12, 16), "open"),
]

BG_ORM = {
    (12, 18, 26): [196, 150, 190],
    (24, 14, 12): [186, 160, 176],
    (10, 22, 20): [198, 158, 184],
    (20, 10, 28): [188, 148, 192],
    (10, 18, 30): [200, 152, 196],
    (22, 18, 8): [182, 164, 170],
    (22, 12, 14): [190, 156, 180],
    (14, 10, 24): [192, 146, 190],
    (10, 16, 24): [198, 150, 188],
    (24, 12, 12): [188, 162, 174],
    (10, 22, 14): [196, 154, 180],
    (20, 16, 12): [184, 168, 174],
    (10, 16, 28): [198, 150, 194],
    (8, 18, 22): [200, 144, 186],
    (18, 10, 12): [184, 158, 178],
    (18, 12, 16): [188, 156, 176],
}


def font(path, size, index=0):
    try:
        return ImageFont.truetype(path, max(6, int(size)), index=index)
    except Exception:
        return ImageFont.load_default()


def fit_text_mask(text, path, max_w, max_h, index=0):
    """Largest crisp anti-aliased text mask fitting inside max_w x max_h."""
    lo, hi = 8, max(12, int(max_h * 1.4) + 8)
    best = None
    best_size = lo
    while lo <= hi:
        mid = (lo + hi) // 2
        f = font(path, mid, index)
        dummy = Image.new("L", (1, 1))
        bbox = ImageDraw.Draw(dummy).textbbox((0, 0), text, font=f)
        w = bbox[2] - bbox[0]
        h = bbox[3] - bbox[1]
        if w <= max_w and h <= max_h:
            best_size = mid
            best = (f, bbox)
            lo = mid + 1
        else:
            hi = mid - 1
    if best is None:
        best = (font(path, best_size, index), ImageDraw.Draw(Image.new("L", (1, 1))).textbbox((0, 0), text, font=font(path, best_size, index)))
    f, bbox = best
    w = max(1, bbox[2] - bbox[0] + 8)
    h = max(1, bbox[3] - bbox[1] + 8)
    img = Image.new("L", (w, h), 0)
    d = ImageDraw.Draw(img)
    d.text((4 - bbox[0], 4 - bbox[1]), text, font=f, fill=255)
    return img


def vertical_text_mask(text, path, size, gap=2):
    f = font(path, size)
    dummy = Image.new("L", (1, 1))
    boxes = []
    for ch in text:
        bbox = ImageDraw.Draw(dummy).textbbox((0, 0), ch, font=f)
        boxes.append((ch, bbox))
    widths = [max(1, b[2] - b[0] + 8) for _, b in boxes]
    heights = [max(1, b[3] - b[1] + 8) for _, b in boxes]
    w = max(widths) if widths else 1
    h = sum(heights) + max(0, len(text) - 1) * gap
    img = Image.new("L", (w, h), 0)
    d = ImageDraw.Draw(img)
    yy = 0
    for (ch, bbox), ch_h in zip(boxes, heights):
        d.text(((w - (bbox[2] - bbox[0])) // 2 - bbox[0] + 2, yy - bbox[1] + 4), ch, font=f, fill=255)
        yy += ch_h + gap
    return img


def shape_mask(draw_fn, ss=2):
    w = CELL * ss
    im = Image.new("L", (w, w), 0)
    d = ImageDraw.Draw(im)
    draw_fn(d, ss)
    return im.resize((CELL, CELL), Image.LANCZOS)


def tint_mask(mask, color, gain=1.0):
    r = mask.point(lambda v: min(255, int(v * gain * color[0] / 255)))
    g = mask.point(lambda v: min(255, int(v * gain * color[1] / 255)))
    b = mask.point(lambda v: min(255, int(v * gain * color[2] / 255)))
    return Image.merge("RGB", (r, g, b))


def apply_mask(albedo, emissive, mask, pos, color, glow=14, core_gain=1.0, glow_gain=0.55, albedo_gain=0.70):
    full = Image.new("L", (CELL, CELL), 0)
    full.paste(mask, pos)
    # Glow halo on both layers.
    if glow > 0:
        halo = full.filter(ImageFilter.GaussianBlur(glow))
        halo = halo.point(lambda v: min(255, int(v * 1.55)))
        emis_glow = tint_mask(halo, color, glow_gain)
        emissive = ImageChops.add(emissive, emis_glow)
        alb_glow = tint_mask(halo, color, glow_gain * 0.45)
        albedo = ImageChops.add(albedo, alb_glow)
    # The tube core overwrites (rather than adds to) whatever is behind it, so
    # overlapping signage shapes can never clip the lettering to white blocks.
    core_col = tuple(min(255, int(c * core_gain)) for c in color)
    core_solid = Image.new("RGB", (CELL, CELL), core_col)
    emissive = Image.composite(core_solid, emissive, full)
    alb_col = tuple(min(255, int(c * albedo_gain)) for c in color)
    alb_solid = Image.new("RGB", (CELL, CELL), alb_col)
    albedo = Image.composite(alb_solid, albedo, full)
    return albedo, emissive


def backing_cell(bg, rng):
    """Dark weathered sign backing plate (albedo + ORM)."""
    albedo = Image.new("RGB", (CELL, CELL), bg)
    draw = ImageDraw.Draw(albedo)
    # Subtle vertical gradient.
    for y in range(CELL):
        k = 0.72 + 0.36 * (1.0 - y / (CELL - 1))
        c = tuple(min(255, int(v * k + 8)) for v in bg)
        draw.line([(0, y), (CELL, y)], fill=c)
    # Weathering: streaks, stains, scratches, panel seam and rivets.
    overlay = Image.new("RGBA", (CELL, CELL), (0, 0, 0, 0))
    od = ImageDraw.Draw(overlay)
    for _ in range(18):
        x = rng.randint(0, CELL)
        w = rng.randint(4, 22)
        y0 = rng.randint(20, CELL // 2)
        y1 = rng.randint(y0 + 40, CELL)
        od.rectangle([x, y0, x + w, y1], fill=(0, 0, 0, rng.randint(8, 22)))
    for _ in range(12):
        x, y = rng.randint(0, CELL), rng.randint(0, CELL)
        r = rng.randint(8, 34)
        od.ellipse([x - r, y - r, x + r, y + r], fill=(rng.randint(60, 120), rng.randint(45, 80), rng.randint(25, 55), rng.randint(10, 26)))
    for _ in range(34):
        x0, y0 = rng.randint(0, CELL), rng.randint(0, CELL)
        ln = rng.randint(10, 70)
        ang = rng.uniform(-0.5, 0.5)
        x1 = int(x0 + math.cos(ang) * ln)
        y1 = int(y0 + math.sin(ang) * ln)
        od.line([(x0, y0), (x1, y1)], fill=(190, 200, 205, rng.randint(12, 42)), width=1)
    albedo = Image.alpha_composite(albedo.convert("RGBA"), overlay).convert("RGB")
    draw = ImageDraw.Draw(albedo)
    # Outer metal frame + inner seam + corner bolts.
    draw.rounded_rectangle([10, 10, CELL - 11, CELL - 11], radius=18, outline=(86, 92, 102), width=7)
    draw.rounded_rectangle([22, 22, CELL - 23, CELL - 23], radius=12, outline=(30, 34, 40), width=3)
    for cx, cy in [(34, 34), (CELL - 35, 34), (34, CELL - 35), (CELL - 35, CELL - 35)]:
        draw.ellipse([cx - 8, cy - 8, cx + 8, cy + 8], fill=(108, 114, 124), outline=(22, 24, 28), width=2)
        draw.ellipse([cx - 3, cy - 3, cx + 3, cy + 3], fill=(34, 36, 40))

    ao, rough, metal = BG_ORM.get(bg, [194, 156, 184])
    orm = Image.new("RGB", (CELL, CELL), (ao, rough, metal))
    od = ImageDraw.Draw(orm)
    for _ in range(120):
        x, y = rng.randint(12, CELL - 12), rng.randint(12, CELL - 12)
        r = rng.randint(3, 26)
        od.ellipse([x - r, y - r, x + r, y + r], fill=(max(40, ao - rng.randint(20, 70)), min(255, rough + rng.randint(-20, 35)), min(255, metal + rng.randint(-30, 25))))
    return albedo, orm


def motif_mask(kind, primary, secondary):
    """Return list of (mask, color) decoration shapes for a motif kind."""
    p, s = primary, secondary
    ops = []
    if kind == "hex":
        def f(d, ss):
            cx, cy, r = 256 * ss, 256 * ss, 176 * ss
            pts = [(cx + r * math.cos(math.radians(60 * i - 30)), cy + r * math.sin(math.radians(60 * i - 30))) for i in range(6)]
            d.line(pts + [pts[0]], fill=255, width=10 * ss)
            r2 = 104 * ss
            pts2 = [(cx + r2 * math.cos(math.radians(60 * i)), cy + r2 * math.sin(math.radians(60 * i))) for i in range(6)]
            d.line(pts2 + [pts2[0]], fill=255, width=6 * ss)
            d.ellipse([cx - 28 * ss, cy - 28 * ss, cx + 28 * ss, cy + 28 * ss], outline=255, width=6 * ss)
        ops.append((shape_mask(f), p))
        def f2(d, ss):
            for i in range(3):
                y = (74 + i * 22) * ss
                d.line([(64 * ss, y), (170 * ss, y)], fill=255, width=4 * ss)
                d.line([(342 * ss, y), (448 * ss, y)], fill=255, width=4 * ss)
        ops.append((shape_mask(f2), s))
    elif kind == "ramen":
        def f(d, ss):
            d.arc([92 * ss, 150 * ss, 420 * ss, 420 * ss], 0, 180, fill=255, width=12 * ss)
            d.line([(92 * ss, 285 * ss), (420 * ss, 285 * ss)], fill=255, width=10 * ss)
            d.arc([152 * ss, 232 * ss, 360 * ss, 340 * ss], 180, 360, fill=255, width=7 * ss)
            for k in [-1, 0, 1]:
                x = (256 + k * 78) * ss
                d.arc([x - 36 * ss, 78 * ss, x + 36 * ss, 176 * ss], 200, 340, fill=255, width=7 * ss)
            d.line([(330 * ss, 80 * ss), (440 * ss, 250 * ss)], fill=255, width=7 * ss)
            d.line([(356 * ss, 70 * ss), (460 * ss, 232 * ss)], fill=255, width=7 * ss)
        ops.append((shape_mask(f), p))
    elif kind == "clinic":
        def f(d, ss):
            d.rounded_rectangle([116 * ss, 116 * ss, 396 * ss, 396 * ss], radius=34 * ss, outline=255, width=10 * ss)
            d.rounded_rectangle([228 * ss, 152 * ss, 284 * ss, 360 * ss], radius=8 * ss, fill=255)
            d.rounded_rectangle([152 * ss, 228 * ss, 360 * ss, 284 * ss], radius=8 * ss, fill=255)
        ops.append((shape_mask(f), s))
        def f2(d, ss):
            pts = [(70 * ss, 452 * ss), (150 * ss, 452 * ss), (188 * ss, 414 * ss), (230 * ss, 486 * ss), (272 * ss, 430 * ss), (310 * ss, 452 * ss), (442 * ss, 452 * ss)]
            d.line(pts, fill=255, width=7 * ss)
        ops.append((shape_mask(f2), p))
    elif kind == "eye":
        def f(d, ss):
            d.arc([60 * ss, 130 * ss, 452 * ss, 382 * ss], 200, 340, fill=255, width=10 * ss)
            d.arc([60 * ss, 130 * ss, 452 * ss, 382 * ss], 20, 160, fill=255, width=10 * ss)
            d.ellipse([190 * ss, 190 * ss, 322 * ss, 322 * ss], outline=255, width=9 * ss)
            d.ellipse([232 * ss, 232 * ss, 280 * ss, 280 * ss], fill=255)
            for k in range(8):
                a = math.radians(k * 45)
                d.line([(256 * ss + math.cos(a) * 150 * ss, 256 * ss + math.sin(a) * 150 * ss),
                        (256 * ss + math.cos(a) * 178 * ss, 256 * ss + math.sin(a) * 178 * ss)], fill=255, width=5 * ss)
        ops.append((shape_mask(f), p))
    elif kind == "transit":
        def f(d, ss):
            pts_a = [(64 * ss, 148 * ss), (238 * ss, 148 * ss), (330 * ss, 252 * ss), (330 * ss, 420 * ss)]
            pts_b = [(64 * ss, 340 * ss), (196 * ss, 340 * ss), (278 * ss, 252 * ss), (452 * ss, 252 * ss)]
            d.line(pts_a, fill=255, width=11 * ss)
            d.line(pts_b, fill=255, width=11 * ss)
            for x, y in [(238, 148), (330, 252), (330, 420), (196, 340), (278, 252), (452, 252)]:
                d.ellipse([(x - 15) * ss, (y - 15) * ss, (x + 15) * ss, (y + 15) * ss], fill=0, outline=255, width=7 * ss)
        ops.append((shape_mask(f), p))
        def f2(d, ss):
            d.ellipse([356 * ss, 102 * ss, 444 * ss, 190 * ss], outline=255, width=7 * ss)
            d.polygon([(400 * ss, 126 * ss), (418 * ss, 162 * ss), (382 * ss, 162 * ss)], fill=255)
        ops.append((shape_mask(f2), s))
    elif kind == "chip":
        def f(d, ss):
            d.rounded_rectangle([144 * ss, 114 * ss, 368 * ss, 338 * ss], radius=20 * ss, outline=255, width=10 * ss)
            d.rounded_rectangle([198 * ss, 168 * ss, 314 * ss, 284 * ss], radius=8 * ss, outline=255, width=6 * ss)
            for k in range(5):
                v = (156 + k * 44) * ss
                d.line([(v, 64 * ss), (v, 114 * ss)], fill=255, width=7 * ss)
                d.line([(v, 338 * ss), (v, 388 * ss)], fill=255, width=7 * ss)
                d.line([(94 * ss, v - 6 * ss), (144 * ss, v - 6 * ss)], fill=255, width=7 * ss)
                d.line([(368 * ss, v - 6 * ss), (418 * ss, v - 6 * ss)], fill=255, width=7 * ss)
            for k in range(8):
                x0 = (60 + k * 50) * ss
                d.polygon([(x0, 452 * ss), (x0 + 28 * ss, 452 * ss), (x0 + 44 * ss, 486 * ss), (x0 + 16 * ss, 486 * ss)], fill=255)
        ops.append((shape_mask(f), p))
    elif kind == "lantern":
        def f(d, ss):
            for cx in [150, 362]:
                d.line([(cx * ss, 50 * ss), (cx * ss, 110 * ss)], fill=255, width=7 * ss)
                d.rounded_rectangle([(cx - 52) * ss, 110 * ss, (cx + 52) * ss, 232 * ss], radius=30 * ss, outline=255, width=9 * ss)
                d.line([((cx - 38) * ss, 132 * ss), ((cx - 38) * ss, 210 * ss)], fill=255, width=5 * ss)
                d.line([((cx + 34) * ss, 132 * ss), ((cx + 34) * ss, 210 * ss)], fill=255, width=5 * ss)
                d.line([((cx - 22) * ss, 244 * ss), ((cx - 22) * ss, 300 * ss)], fill=255, width=5 * ss)
                d.line([(cx * ss, 244 * ss), (cx * ss, 314 * ss)], fill=255, width=5 * ss)
                d.line([((cx + 22) * ss, 244 * ss), ((cx + 22) * ss, 300 * ss)], fill=255, width=5 * ss)
        ops.append((shape_mask(f), p))
        ops.append((shape_mask(lambda d, ss: d.rounded_rectangle([44 * ss, 392 * ss, 468 * ss, 486 * ss], radius=14 * ss, outline=255, width=7 * ss)), s))
    elif kind == "wave":
        def f(d, ss):
            for k in range(15):
                x = (72 + k * 27) * ss
                h = 24 + rng_bar(k) * 120
                d.rounded_rectangle([x - 7 * ss, (420 - h) * ss, x + 7 * ss, 420 * ss], radius=5 * ss, fill=255)
            pts = []
            for i in range(41):
                x = (60 + i * 9.8) * ss
                y = (150 + math.sin(i * 0.62) * 38) * ss
                pts.append((x, y))
            d.line(pts, fill=255, width=6 * ss)
        ops.append((shape_mask(f), p))
    elif kind == "hotel":
        def f(d, ss):
            for k in range(4):
                x = (282 + k * 36) * ss
                d.polygon([(x, 190 * ss), (x + 22 * ss, 190 * ss), (x + 22 * ss, 320 * ss), (x + 42 * ss, 300 * ss), (x + 42 * ss, 322 * ss), (x + 11 * ss, 356 * ss), (x, 356 * ss)], fill=255)
            for k in range(3):
                cx = (86 + k * 50) * ss
                d.polygon([(cx, 396 * ss), (cx + 14 * ss, 424 * ss), (cx + 44 * ss, 428 * ss), (cx + 20 * ss, 446 * ss), (cx + 28 * ss, 476 * ss), (cx, 458 * ss), (cx - 28 * ss, 476 * ss), (cx - 20 * ss, 446 * ss), (cx - 44 * ss, 428 * ss), (cx - 14 * ss, 424 * ss)], fill=255)
        ops.append((shape_mask(f), p))
        ops.append((shape_mask(lambda d, ss: d.line([(64 * ss, 64 * ss), (448 * ss, 64 * ss)], fill=255, width=7 * ss)), s))
    elif kind == "seal":
        def f(d, ss):
            cx, cy = 256 * ss, 256 * ss
            for r, w in [(178, 10), (142, 5)]:
                d.ellipse([cx - r * ss, cy - r * ss, cx + r * ss, cy + r * ss], outline=255, width=w * ss)
            for k in range(12):
                a = math.radians(k * 30)
                r0, r1 = 146 * ss, 176 * ss
                d.line([(cx + math.cos(a) * r0, cy + math.sin(a) * r0), (cx + math.cos(a) * r1, cy + math.sin(a) * r1)], fill=255, width=5 * ss)
            d.arc([168 * ss, 168 * ss, 344 * ss, 344 * ss], 200, 520, fill=255, width=8 * ss)
            d.ellipse([226 * ss, 226 * ss, 286 * ss, 286 * ss], fill=255)
        ops.append((shape_mask(f), p))
        ops.append((shape_mask(lambda d, ss: d.rounded_rectangle([40 * ss, 440 * ss, 472 * ss, 480 * ss], radius=8 * ss, outline=255, width=5 * ss)), s))
    elif kind == "pharmacy":
        def f(d, ss):
            d.ellipse([76 * ss, 76 * ss, 436 * ss, 436 * ss], outline=255, width=10 * ss)
            d.rounded_rectangle([226 * ss, 118 * ss, 286 * ss, 394 * ss], radius=7 * ss, fill=255)
            d.rounded_rectangle([118 * ss, 226 * ss, 394 * ss, 286 * ss], radius=7 * ss, fill=255)
        ops.append((shape_mask(f), p))
        def f2(d, ss):
            d.rounded_rectangle([300 * ss, 410 * ss, 442 * ss, 468 * ss], radius=29 * ss, outline=255, width=6 * ss)
            d.line([(372 * ss, 410 * ss), (372 * ss, 468 * ss)], fill=255, width=5 * ss)
        ops.append((shape_mask(f2), s))
    elif kind == "gear":
        def f(d, ss):
            cx, cy = 256 * ss, 256 * ss
            d.ellipse([cx - 140 * ss, cy - 140 * ss, cx + 140 * ss, cy + 140 * ss], outline=255, width=12 * ss)
            d.ellipse([cx - 58 * ss, cy - 58 * ss, cx + 58 * ss, cy + 58 * ss], outline=255, width=8 * ss)
            for k in range(10):
                a = math.radians(k * 36)
                x0 = cx + math.cos(a) * 142 * ss
                y0 = cy + math.sin(a) * 142 * ss
                x1 = cx + math.cos(a) * 182 * ss
                y1 = cy + math.sin(a) * 182 * ss
                d.line([(x0, y0), (x1, y1)], fill=255, width=22 * ss)
        ops.append((shape_mask(f), p))
    elif kind == "orbit":
        def f(d, ss):
            cx, cy = 256 * ss, 256 * ss
            d.ellipse([cx - 176 * ss, cy - 112 * ss, cx + 176 * ss, cy + 112 * ss], outline=255, width=8 * ss)
            d.ellipse([cx - 112 * ss, cy - 176 * ss, cx + 112 * ss, cy + 176 * ss], outline=255, width=6 * ss)
            d.ellipse([cx - 46 * ss, cy - 46 * ss, cx + 46 * ss, cy + 46 * ss], outline=255, width=7 * ss)
            for k in range(6):
                a = math.radians(k * 60 + 18)
                d.ellipse([cx + math.cos(a) * 176 * ss - 10 * ss, cy + math.sin(a) * 112 * ss - 10 * ss,
                           cx + math.cos(a) * 176 * ss + 10 * ss, cy + math.sin(a) * 112 * ss + 10 * ss], fill=255)
        ops.append((shape_mask(f), p))
    elif kind == "data":
        def f(d, ss):
            for k in range(7):
                y = (100 + k * 46) * ss
                d.line([(64 * ss, y), (448 * ss, y)], fill=255, width=3 * ss)
            for k in range(7):
                x = (100 + k * 52) * ss
                d.line([(x, 74 * ss), (x, 372 * ss)], fill=255, width=3 * ss)
            for bx in range(12):
                w = 5 + (bx * 7) % 9
                x = (80 + bx * 30) * ss
                d.rectangle([x, 408 * ss, x + w * ss, 472 * ss], fill=255)
        ops.append((shape_mask(f), p))
    elif kind == "bar":
        def f(d, ss):
            d.polygon([(206 * ss, 92 * ss), (306 * ss, 92 * ss), (292 * ss, 170 * ss), (220 * ss, 170 * ss)], fill=255)
            d.rectangle([244 * ss, 170 * ss, 268 * ss, 326 * ss], fill=255)
            d.rectangle([214 * ss, 326 * ss, 298 * ss, 350 * ss], fill=255)
            d.arc([136 * ss, 300 * ss, 376 * ss, 486 * ss], 0, 180, fill=255, width=8 * ss)
            for x, y, r in [(120, 150, 14), (80, 240, 9), (404, 130, 16), (432, 214, 8)]:
                d.ellipse([(x - r) * ss, (y - r) * ss, (x + r) * ss, (y + r) * ss], outline=255, width=5 * ss)
        ops.append((shape_mask(f), p))
    elif kind == "open":
        def f(d, ss):
            cx, cy = 256 * ss, 256 * ss
            d.ellipse([cx - 170 * ss, cy - 170 * ss, cx + 170 * ss, cy + 170 * ss], outline=255, width=10 * ss)
            d.line([(cx, cy), (cx, cy - 104 * ss)], fill=255, width=9 * ss)
            d.line([(cx, cy), (cx + 78 * ss, cy + 30 * ss)], fill=255, width=9 * ss)
            for k in range(12):
                a = math.radians(k * 30)
                d.line([(cx + math.cos(a) * 150 * ss, cy + math.sin(a) * 150 * ss),
                        (cx + math.cos(a) * 164 * ss, cy + math.sin(a) * 164 * ss)], fill=255, width=4 * ss)
        ops.append((shape_mask(f), p))
        ops.append((shape_mask(lambda d, ss: d.line([(70 * ss, 460 * ss), (442 * ss, 460 * ss)], fill=255, width=8 * ss)), s))
    return ops


def rng_bar(k):
    return [0.55, 0.9, 0.35, 0.75, 0.62, 0.95, 0.4, 0.82, 0.25, 0.7, 0.55, 0.88, 0.3, 0.65, 0.78][k % 15]


def render_sign(slot, spec):
    title, sub, jp, primary, secondary, bg, motif = spec
    rng = random.Random(0xB400 + slot * 977)
    albedo, orm = backing_cell(bg, rng)
    emissive = Image.new("RGB", (CELL, CELL), (0, 0, 0))

    def op(mask, pos, color, **kw):
        nonlocal albedo, emissive
        albedo, emissive = apply_mask(albedo, emissive, mask, pos, color, **kw)

    # Decorative motif behind/behind text.
    for m, c in motif_mask(motif, primary, secondary):
        op(m, (0, 0), c, glow=10, core_gain=0.72, glow_gain=0.4, albedo_gain=0.55)

    # Main title + subtitle + Japanese line. Alternate vertical Japanese for variety.
    vertical = slot in (3, 6, 8, 14)
    title_w = 340 if vertical else 420
    title_h = 128 if len(title) > 9 else 150
    title_mask = fit_text_mask(title, FONT_LATIN_BOLD, title_w, title_h)
    title_x = 44 + (title_w - title_mask.width) // 2
    op(title_mask, (title_x, 150 + (144 - title_mask.height) // 2), primary, glow=15, core_gain=1.0, glow_gain=0.58, albedo_gain=0.72)

    sub_w = 280 if vertical else 360
    sub_mask = fit_text_mask(sub, FONT_LATIN_BOLD, sub_w, 34)
    sub_x = 58 + (sub_w - sub_mask.width) // 2
    op(sub_mask, (sub_x, 320), secondary, glow=8, core_gain=0.85, glow_gain=0.4, albedo_gain=0.70)

    if vertical:
        jp_mask = vertical_text_mask(jp, FONT_CJK_BLACK, 52, gap=4)
        if jp_mask.height > 220:
            jp_mask = vertical_text_mask(jp, FONT_CJK_BLACK, 42, gap=2)
        op(jp_mask, (454 - jp_mask.width // 2, 338 - jp_mask.height // 2), secondary, glow=12, core_gain=0.95, glow_gain=0.5, albedo_gain=0.74)
    else:
        jp_mask = fit_text_mask(jp, FONT_CJK_BLACK, 250, 112)
        op(jp_mask, (64, 378), primary, glow=12, core_gain=0.95, glow_gain=0.5, albedo_gain=0.74)

    # Thin accent rule + little status blocks.
    rule = shape_mask(lambda d, ss: d.rounded_rectangle([64 * ss, 362 * ss, 448 * ss, 370 * ss], radius=4 * ss, fill=255))
    op(rule, (0, 0), secondary, glow=6, core_gain=0.7, glow_gain=0.35, albedo_gain=0.7)
    blocks = shape_mask(lambda d, ss: [d.rectangle([(64 + k * 26) * ss, 462 * ss, (80 + k * 26) * ss, 486 * ss], fill=255) for k in range(5)])
    op(blocks, (0, 0), primary, glow=5, core_gain=0.65, glow_gain=0.3, albedo_gain=0.7)

    # ORM: neon tubes/faces become glossy dielectric; backing stays weathered metal.
    emis_l = emissive.convert("L")
    active = emis_l.point(lambda v: min(255, int(v * 1.4)))
    ao = orm.getchannel("R")
    rough = orm.getchannel("G")
    metal = orm.getchannel("B")
    inv = active.point(lambda v: 255 - v)
    # final_rough = rough*inv/255 + 42*active/255
    r1 = ImageChops.multiply(rough, inv)
    r2 = ImageChops.multiply(active, Image.new("L", (CELL, CELL), 44))
    rough_out = ImageChops.add(r1, r2)
    m1 = ImageChops.multiply(metal, inv)
    m2 = ImageChops.multiply(active, Image.new("L", (CELL, CELL), 18))
    metal_out = ImageChops.add(m1, m2)
    ao_out = ImageChops.add(ao, active.point(lambda v: v // 3))
    height = Image.new("L", (CELL, CELL), 128)
    orm_out = Image.merge("RGB", (ao_out, rough_out, metal_out))
    return albedo, emissive, orm_out


def render_street_markings():
    """4x4 512 px road-marking / cover decal atlas with transparent background."""
    albedo = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    orm = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    names = []

    def paint(col, alpha=235):
        return (col[0], col[1], col[2], alpha)

    def white_cell(draw_fn):
        ss = 2
        w = CELL * ss
        im = Image.new("RGBA", (w, w), (0, 0, 0, 0))
        draw_fn(ImageDraw.Draw(im), ss, im)
        return im.resize((CELL, CELL), Image.LANCZOS)

    def text_cell(text, max_w, max_h):
        ss = 2
        cell = Image.new("RGBA", (CELL * ss, CELL * ss), (0, 0, 0, 0))
        m = fit_text_mask(text, FONT_LATIN_BOLD, max_w // 2, max_h // 2)
        m = m.resize((m.width * 2, m.height * 2), Image.LANCZOS)
        col = Image.new("RGBA", m.size, (238, 238, 230, 235))
        col.putalpha(m.point(lambda v: int(v * 0.92)))
        cell.alpha_composite(col, ((CELL * ss - col.width) // 2, (CELL * ss - col.height) // 2))
        return cell.resize((CELL, CELL), Image.LANCZOS)

    def make_orm(rgba, ao=236, rough=168, metal=0):
        r, g, b, a = rgba.split()
        return Image.merge("RGBA", (
            Image.new("L", rgba.size, ao),
            Image.new("L", rgba.size, rough),
            Image.new("L", rgba.size, metal),
            Image.new("L", rgba.size, 128),
        )).copy() if False else Image.merge("RGBA", (
            Image.new("L", rgba.size, ao),
            Image.new("L", rgba.size, rough),
            Image.new("L", rgba.size, metal),
            a,
        ))

    # 0 Crosswalk stripes (white bars, transparent gaps)
    def c0(d, ss, im):
        for k in range(6):
            x = (34 + k * 78) * ss
            d.rounded_rectangle([x, 26 * ss, (x + 40 * ss), 486 * ss], radius=6 * ss, fill=paint((236, 236, 228)))
        for k in range(22):
            r = random.Random(100 + k)
            x, y = r.randint(20, 480), r.randint(20, 480)
            if (x % 78) < 52:
                d.rectangle([x * ss, y * ss, (x + 12) * ss, (y + 5) * ss], fill=(0, 0, 0, 0))

    # 1 Straight arrow
    def c1(d, ss, im):
        w = paint((238, 238, 230))
        d.rounded_rectangle([212 * ss, 190 * ss, 300 * ss, 474 * ss], radius=10 * ss, fill=w)
        d.polygon([(256 * ss, 40 * ss), (386 * ss, 208 * ss), (126 * ss, 208 * ss)], fill=w)

    # 2 Left arrow
    def c2(d, ss, im):
        w = paint((238, 238, 230))
        d.polygon([(256 * ss, 42 * ss), (382 * ss, 188 * ss), (130 * ss, 188 * ss)], fill=w)
        d.rounded_rectangle([210 * ss, 150 * ss, 302 * ss, 356 * ss], radius=8 * ss, fill=w)
        d.polygon([(58 * ss, 356 * ss), (230 * ss, 232 * ss), (230 * ss, 480 * ss)], fill=w)
        d.rounded_rectangle([214 * ss, 322 * ss, 430 * ss, 408 * ss], radius=8 * ss, fill=w)

    # 3 Right arrow
    def c3(d, ss, im):
        w = paint((238, 238, 230))
        d.polygon([(256 * ss, 42 * ss), (382 * ss, 188 * ss), (130 * ss, 188 * ss)], fill=w)
        d.rounded_rectangle([210 * ss, 150 * ss, 302 * ss, 356 * ss], radius=8 * ss, fill=w)
        d.polygon([(454 * ss, 356 * ss), (282 * ss, 232 * ss), (282 * ss, 480 * ss)], fill=w)
        d.rounded_rectangle([82 * ss, 322 * ss, 298 * ss, 408 * ss], radius=8 * ss, fill=w)

    # 4 Straight + left lane
    def c4(d, ss, im):
        w = paint((238, 238, 230))
        d.rounded_rectangle([330 * ss, 224 * ss, 404 * ss, 470 * ss], radius=8 * ss, fill=w)
        d.polygon([(367 * ss, 140 * ss), (464 * ss, 240 * ss), (270 * ss, 240 * ss)], fill=w)
        d.rounded_rectangle([96 * ss, 224 * ss, 170 * ss, 340 * ss], radius=8 * ss, fill=w)
        d.polygon([(36 * ss, 352 * ss), (150 * ss, 248 * ss), (150 * ss, 456 * ss)], fill=w)
        d.rounded_rectangle([96 * ss, 352 * ss, 250 * ss, 414 * ss], radius=8 * ss, fill=w)

    # 5 U-turn arrow
    def c5(d, ss, im):
        w = paint((238, 238, 230))
        d.arc([132 * ss, 66 * ss, 380 * ss, 300 * ss], 0, 180, fill=w, width=40 * ss)
        d.rounded_rectangle([132 * ss, 170 * ss, 172 * ss, 472 * ss], radius=8 * ss, fill=w)
        d.rounded_rectangle([340 * ss, 170 * ss, 380 * ss, 380 * ss], radius=8 * ss, fill=w)
        d.polygon([(132 * ss, 478 * ss), (52 * ss, 372 * ss), (212 * ss, 372 * ss)], fill=w)

    # 6 Yellow double centerline
    def c6(d, ss, im):
        y = paint((240, 198, 34))
        d.rounded_rectangle([202 * ss, 16 * ss, 238 * ss, 496 * ss], radius=5 * ss, fill=y)
        d.rounded_rectangle([274 * ss, 16 * ss, 310 * ss, 496 * ss], radius=5 * ss, fill=y)

    # 7 White dashed lane line
    def c7(d, ss, im):
        w = paint((238, 238, 230))
        for k in range(4):
            y = (12 + k * 132) * ss
            d.rounded_rectangle([230 * ss, y, 282 * ss, y + 78 * ss], radius=5 * ss, fill=w)

    # 8 Stop bar
    def c8(d, ss, im):
        w = paint((238, 238, 230))
        d.rounded_rectangle([24 * ss, 212 * ss, 488 * ss, 300 * ss], radius=8 * ss, fill=w)

    # 9 Chevron hatching
    def c9(d, ss, im):
        w = paint((238, 238, 230))
        for k in range(5):
            x0 = (-40 + k * 112) * ss
            d.polygon([(x0, 460 * ss), (x0 + 50 * ss, 460 * ss), (x0 + 190 * ss, 52 * ss), (x0 + 140 * ss, 52 * ss)], fill=w)
        d.rectangle([0, 0, CELL * ss, 26 * ss], fill=w)
        d.rectangle([0, 486 * ss, CELL * ss, CELL * ss], fill=w)

    # 10 Manhole cover (opaque cast iron)
    def c10(d, ss, im):
        iron = (74, 77, 82, 245)
        d.ellipse([56 * ss, 56 * ss, 456 * ss, 456 * ss], fill=iron)
        d.ellipse([74 * ss, 74 * ss, 438 * ss, 438 * ss], outline=(126, 130, 136, 255), width=7 * ss)
        for r in [104, 140, 176]:
            d.ellipse([(256 - r) * ss, (256 - r) * ss, (256 + r) * ss, (256 + r) * ss], outline=(44, 47, 52, 255), width=5 * ss)
        for k in range(12):
            a = math.radians(k * 30)
            x0 = (256 + math.cos(a) * 52) * ss
            y0 = (256 + math.sin(a) * 52) * ss
            x1 = (256 + math.cos(a) * 196) * ss
            y1 = (256 + math.sin(a) * 196) * ss
            d.line([(x0, y0), (x1, y1)], fill=(132, 136, 142, 220), width=5 * ss)
        d.ellipse([236 * ss, 236 * ss, 276 * ss, 276 * ss], fill=(34, 36, 40, 255))

    # 11 Drain grate
    def c11(d, ss, im):
        iron = (66, 69, 74, 245)
        d.rounded_rectangle([56 * ss, 70 * ss, 456 * ss, 442 * ss], radius=16 * ss, fill=iron)
        d.rounded_rectangle([76 * ss, 90 * ss, 436 * ss, 422 * ss], radius=8 * ss, fill=(24, 26, 30, 255))
        for k in range(6):
            x = (102 + k * 58) * ss
            d.rounded_rectangle([x, 100 * ss, x + 26 * ss, 412 * ss], radius=6 * ss, fill=(116, 120, 126, 255))

    # 13 Bike lane
    def c13(d, ss, im):
        w = paint((238, 238, 230))
        for cx in (148, 364):
            d.ellipse([(cx - 82) * ss, 252 * ss, (cx + 82) * ss, 416 * ss], outline=w, width=16 * ss)
            d.ellipse([(cx - 14) * ss, 320 * ss, (cx + 14) * ss, 348 * ss], fill=w)
        pts = [(148, 334), (224, 200), (300, 334), (148, 334)]
        d.line([(p[0] * ss, p[1] * ss) for p in pts], fill=w, width=14 * ss)
        d.line([(224 * ss, 200 * ss), (342 * ss, 200 * ss), (364 * ss, 334 * ss)], fill=w, width=14 * ss)
        d.line([(224 * ss, 200 * ss), (216 * ss, 154 * ss), (272 * ss, 154 * ss)], fill=w, width=12 * ss)

    # 14 Taxi zone yellow hatch
    def c14(d, ss, im):
        y = paint((240, 198, 34))
        d.rounded_rectangle([24 * ss, 24 * ss, 488 * ss, 488 * ss], radius=20 * ss, outline=y, width=20 * ss)
        for k in range(4):
            x0 = (-40 + k * 160) * ss
            d.polygon([(x0, 460 * ss), (x0 + 56 * ss, 460 * ss), (x0 + 210 * ss, 52 * ss), (x0 + 154 * ss, 52 * ss)], fill=y)

    entries = [
        ("crosswalk_stripes", white_cell(c0), False),
        ("arrow_straight", white_cell(c1), False),
        ("arrow_left", white_cell(c2), False),
        ("arrow_right", white_cell(c3), False),
        ("arrow_straight_left", white_cell(c4), False),
        ("arrow_uturn", white_cell(c5), False),
        ("centerline_double_yellow", white_cell(c6), False),
        ("lane_dashed_white", white_cell(c7), False),
        ("stop_bar", white_cell(c8), False),
        ("hatch_chevrons", white_cell(c9), False),
        ("manhole_cover", white_cell(c10), True),
        ("drain_grate", white_cell(c11), True),
        ("parking_p", text_cell("P", 360, 380), False),
        ("bike_lane", white_cell(c13), False),
        ("taxi_zone_hatch", white_cell(c14), False),
        ("road_text_slow", text_cell("SLOW", 760, 260), False),
    ]
    for slot, (name, rgba, iron) in enumerate(entries):
        if iron:
            orm_rgba = make_orm(rgba, ao=205, rough=132, metal=205)
        else:
            orm_rgba = make_orm(rgba, ao=242, rough=170, metal=0)
        x = (slot % GRID) * CELL
        y = (slot // GRID) * CELL
        albedo.alpha_composite(rgba, (x, y))
        orm.alpha_composite(orm_rgba, (x, y))
        names.append({"slot": slot, "name": name})
    return albedo, orm, names

def main(out_dir):
    os.makedirs(out_dir, exist_ok=True)
    sign_albedo = Image.new("RGB", (SIZE, SIZE), (0, 0, 0))
    sign_emissive = Image.new("RGB", (SIZE, SIZE), (0, 0, 0))
    sign_orm = Image.new("RGB", (SIZE, SIZE), (128, 128, 128))
    panels = []
    for slot, spec in enumerate(PALETTES):
        albedo, emissive, orm = render_sign(slot, spec)
        x = (slot % GRID) * CELL
        y = (slot // GRID) * CELL
        sign_albedo.paste(albedo, (x, y))
        sign_emissive.paste(emissive, (x, y))
        sign_orm.paste(orm, (x, y))
        panels.append({
            "slot": slot,
            "name": spec[0],
            "subtitle": spec[1],
            "jp": spec[2],
            "emissive_tint": [min(1.0, spec[3][0] / 255.0), min(1.0, spec[3][1] / 255.0), min(1.0, spec[3][2] / 255.0)],
        })
    # ORM alpha = height (128) for engine layout even though RGB PNG is enough.
    sign_orm_rgba = sign_orm.convert("RGBA")
    # Add subtle height channel: tube mask raises height slightly.
    tube_l = sign_emissive.convert("L")
    height = tube_l.point(lambda v: 128 + v // 3)
    sign_orm_rgba.putalpha(height)

    sign_albedo.save(os.path.join(out_dir, "cyber_signage_albedo.png"))
    sign_emissive.save(os.path.join(out_dir, "cyber_signage_emissive.png"))
    sign_orm_rgba.save(os.path.join(out_dir, "cyber_signage_orm.png"))

    road_albedo, road_orm, road_names = render_street_markings()
    road_albedo.save(os.path.join(out_dir, "street_markings_albedo.png"))
    road_orm.save(os.path.join(out_dir, "street_markings_orm.png"))

    with open(os.path.join(out_dir, "atlas_info.json"), "w") as f:
        json.dump({
            "atlas_cols": GRID,
            "atlas_rows": GRID,
            "resolution": SIZE,
            "panels": panels,
            "street_markings": road_names,
        }, f, indent=2)

    # Preview: signs composite (albedo + saturated emissive) plus road markings strip.
    preview = Image.new("RGB", (SIZE, SIZE + 512), (8, 9, 12))
    # Screen composite keeps neon saturated without clipping lettering to white.
    comp = ImageChops.screen(sign_albedo, sign_emissive)
    preview.paste(comp, (0, 0))
    # Road markings: 16 cells resized to 256 px in 8 columns x 2 rows over asphalt.
    asphalt = Image.new("RGB", (SIZE, 512), (34, 35, 38))
    preview.paste(asphalt, (0, SIZE))
    for slot in range(16):
        cx = (slot % 8) * 256
        cy = SIZE + (slot // 8) * 256
        cell = road_albedo.crop(((slot % GRID) * CELL, (slot // GRID) * CELL, (slot % GRID + 1) * CELL, (slot // GRID + 1) * CELL)).resize((256, 256), Image.LANCZOS)
        bg = Image.new("RGBA", (256, 256), (38, 39, 42, 255))
        bg.alpha_composite(cell)
        preview.paste(bg.convert("RGB"), (cx, cy))
    preview.save(os.path.join(out_dir, "signage_atlas_preview.png"))

    road_preview = Image.new("RGB", (SIZE, SIZE), (34, 35, 38))
    for slot in range(16):
        x = (slot % GRID) * CELL
        y = (slot // GRID) * CELL
        bg = Image.new("RGBA", (CELL, CELL), (36, 37, 40, 255))
        cell = road_albedo.crop((x, y, x + CELL, y + CELL))
        bg.alpha_composite(cell)
        road_preview.paste(bg.convert("RGB"), (x, y))
    road_preview.save(os.path.join(out_dir, "street_markings_preview.png"))

    print(f"wrote signage atlas ({SIZE}x{SIZE}) + markings + previews to {out_dir}")
    for p in ("cyber_signage_albedo.png", "cyber_signage_emissive.png", "cyber_signage_orm.png",
              "street_markings_albedo.png", "street_markings_orm.png",
              "signage_atlas_preview.png", "street_markings_preview.png", "atlas_info.json"):
        print(" ", os.path.join(out_dir, p))


if __name__ == "__main__":
    target = sys.argv[1] if len(sys.argv) > 1 else OUT
    main(target)
