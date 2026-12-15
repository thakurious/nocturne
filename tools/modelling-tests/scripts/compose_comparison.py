"""
Composite the CAD+bake vs current-style turntable renders side by side,
one image per view: top row shaded, bottom row clay; left column CAD+bake,
right column current-style. Also composites the Poly Haven scan in, when
available, as a third column.

Run with: venv/bin/python -I scripts/compose_comparison.py
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

WORK = Path(__file__).resolve().parent.parent
BLEND_OUT = WORK / "out" / "blender"
CAPTURES = WORK.parent.parent / "captures" / "modelling-tests"
CAPTURES.mkdir(parents=True, exist_ok=True)

VIEWS = ["front", "3q", "side", "back"]
LABEL_H = 28
PAD = 4


def load(name):
    p = BLEND_OUT / name
    if p.exists():
        return Image.open(p).convert("RGB")
    return None


def label_strip(w, text):
    img = Image.new("RGB", (w, LABEL_H), (30, 30, 32))
    d = ImageDraw.Draw(img)
    d.text((6, 6), text, fill=(230, 230, 230))
    return img


for view in VIEWS:
    cad_shaded = load(f"turntable_cad_bake_{view}_shaded.png")
    cur_shaded = load(f"turntable_current_style_{view}_shaded.png")
    cad_clay = load(f"turntable_cad_bake_{view}_clay.png")
    cur_clay = load(f"turntable_current_style_{view}_clay.png")
    scan_shaded = load(f"turntable_scan_{view}_shaded.png")

    tiles_top = [t for t in [cad_shaded, cur_shaded, scan_shaded] if t is not None]
    tiles_bot = [cad_clay, cur_clay]
    w, h = tiles_top[0].size
    ncols = len(tiles_top)

    labels_top = ["CAD + bake (shaded)", "Current style (shaded)", "Poly Haven scan (shaded)"][:ncols]
    labels_bot = ["CAD + bake (clay)", "Current style (clay)"]

    out_w = ncols * w + (ncols - 1) * PAD
    out_h = (LABEL_H + h) * 2 + PAD
    canvas = Image.new("RGB", (out_w, out_h), (255, 255, 255))

    y = 0
    for row_tiles, row_labels in [(tiles_top, labels_top), (tiles_bot, labels_bot)]:
        x = 0
        for tile, lbl in zip(row_tiles, row_labels):
            canvas.paste(label_strip(w, lbl), (x, y))
            canvas.paste(tile, (x, y + LABEL_H))
            x += w + PAD
        y += LABEL_H + h + PAD

    out_path = CAPTURES / f"comparison_{view}.png"
    canvas.save(out_path)
    print(f"wrote {out_path}")

print("DONE compose")
