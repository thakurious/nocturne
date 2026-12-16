"""Procedural PBR baking for Nocturne's hero forge (headless, deterministic).

Generates seamless 1024x1024 (or 2048x2048) PNG texture sets — sRGB albedo,
tangent-space normal (+Y OpenGL) and ORM (R=AO, G=roughness, B=metallic) —
with numpy only, then embeds the exact PNG bytes into exported .glb files and
writes glTF materials matching what nocturne_asset::glb expects.
"""

import os
import io
import json
import struct
import zlib
import numpy as np

TAU = np.pi * 2.0

# ---------------------------------------------------------------- PNG writer / reader


def write_png(path, arr):
    """Write HxWx3 or HxWx4 uint8 array as a PNG (no external dependencies)."""
    arr = np.ascontiguousarray(arr, dtype=np.uint8)
    h, w, c = arr.shape
    color_type = 2 if c == 3 else 6
    raw = np.empty((h, w * c + 1), dtype=np.uint8)
    raw[:, 0] = 0
    raw[:, 1:] = arr.reshape(h, w * c)

    def chunk(tag, data):
        return struct.pack('>I', len(data)) + tag + data + struct.pack('>I', zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack('>IIBBBBB', w, h, 8, color_type, 0, 0, 0)
    png = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', ihdr) + chunk(b'IDAT', zlib.compress(raw.tobytes(), 6)) + chunk(b'IEND', b'')
    with open(path, 'wb') as fh:
        fh.write(png)
    return path


def png_size(path):
    with open(path, 'rb') as fh:
        head = fh.read(26)
    if len(head) < 26 or head[:8] != b'\x89PNG\r\n\x1a\n':
        return None
    w, h = struct.unpack('>II', head[16:24])
    return w, h


# ---------------------------------------------------------------- periodic noise primitives


def periodic_noise(u, v, fx, fy, seed):
    gx = max(1, int(round(fx)))
    gy = max(1, int(round(fy)))
    rng = np.random.default_rng(seed)
    grid = rng.random((gy, gx), dtype=np.float32)
    x = (u % 1.0) * gx
    y = (v % 1.0) * gy
    x0 = np.floor(x).astype(np.int32) % gx
    y0 = np.floor(y).astype(np.int32) % gy
    x1 = (x0 + 1) % gx
    y1 = (y0 + 1) % gy
    tx = x - np.floor(x)
    ty = y - np.floor(y)
    tx = tx * tx * (3.0 - 2.0 * tx)
    ty = ty * ty * (3.0 - 2.0 * ty)
    n00 = grid[y0, x0]
    n10 = grid[y0, x1]
    n01 = grid[y1, x0]
    n11 = grid[y1, x1]
    return (n00 * (1 - tx) + n10 * tx) * (1 - ty) + (n01 * (1 - tx) + n11 * tx) * ty


def fbm(u, v, fx, fy, octaves=5, seed=0, persistence=0.5, lacunarity=2.0):
    total = np.zeros(u.shape, dtype=np.float32)
    amp = 1.0
    norm = 0.0
    ffx, ffy = float(fx), float(fy)
    for k in range(octaves):
        total += amp * periodic_noise(u, v, ffx, ffy, seed + k * 101)
        norm += amp
        amp *= persistence
        ffx *= lacunarity
        ffy *= lacunarity
    return total / norm


def ridged(u, v, fx, fy, octaves=4, seed=0):
    total = np.zeros(u.shape, dtype=np.float32)
    amp = 1.0
    norm = 0.0
    ffx, ffy = float(fx), float(fy)
    for k in range(octaves):
        n = periodic_noise(u, v, ffx, ffy, seed + k * 71)
        total += amp * (1.0 - np.abs(n * 2.0 - 1.0))
        norm += amp
        amp *= 0.55
        ffx *= 2.0
        ffy *= 2.0
    return total / norm


def voronoi(u, v, cells, seed, jitter=0.85, cells_y=None):
    cy = cells if cells_y is None else cells_y
    cx_n = cells
    rng = np.random.default_rng(seed)
    px = (rng.random((cy, cx_n), dtype=np.float32) - 0.5) * jitter + 0.5
    py = (rng.random((cy, cx_n), dtype=np.float32) - 0.5) * jitter + 0.5
    cr = rng.random((cy, cx_n), dtype=np.float32)
    x = (u % 1.0) * cx_n
    y = (v % 1.0) * cy
    cx = np.floor(x).astype(np.int32)
    cyi = np.floor(y).astype(np.int32)
    F1 = np.full(u.shape, 9.0, dtype=np.float32)
    F2 = F1.copy()
    RID = np.zeros(u.shape, dtype=np.float32)
    DX = np.zeros_like(F1)
    DY = np.zeros_like(F1)
    for oy in (-1, 0, 1):
        for ox in (-1, 0, 1):
            ix = cx + ox
            iy = cyi + oy
            wx = ix % cx_n
            wy = iy % cy
            qx = ix + px[wy, wx]
            qy = iy + py[wy, wx]
            dx = x - qx
            dy = y - qy
            d = np.sqrt(dx * dx + dy * dy)
            closer = d < F1
            F2 = np.where(closer, F1, np.minimum(F2, d))
            RID = np.where(closer, cr[wy, wx], RID)
            DX = np.where(closer, dx, DX)
            DY = np.where(closer, dy, DY)
            F1 = np.where(closer, d, F1)
    return F1, F2, RID, DX, DY


def blur(arr, radius=1):
    out = arr.astype(np.float32)
    for _ in range(radius):
        out = (out + np.roll(out, 1, 0) + np.roll(out, -1, 0) + np.roll(out, 1, 1) + np.roll(out, -1, 1)) / 5.0
    return out


def normal_from_height(height, strength=4.0):
    """Tangent-space normal map (+Y OpenGL; image rows increase downward)."""
    dx = (np.roll(height, -1, axis=1) - np.roll(height, 1, axis=1)) * 0.5
    dy = (np.roll(height, -1, axis=0) - np.roll(height, 1, axis=0)) * 0.5
    nx = -dx * strength
    ny = dy * strength
    nz = np.ones_like(nx)
    ln = np.sqrt(nx * nx + ny * ny + nz * nz)
    nx /= ln
    ny /= ln
    nz /= ln
    out = np.empty(px_shape(height) + (3,), dtype=np.float32)
    out[..., 0] = nx * 0.5 + 0.5
    out[..., 1] = ny * 0.5 + 0.5
    out[..., 2] = nz * 0.5 + 0.5
    return np.clip(out * 255.0, 0, 255).astype(np.uint8)


def px_shape(arr):
    return arr.shape


def cavity(height, radius=5):
    """Approximate ambient-occlusion cavity from a height field."""
    b = blur(blur(height, radius), radius)
    cav = np.clip((b - height) * 3.0 + 0.5, 0.0, 1.0)
    return cav


def mix(a, b, t):
    t = np.asarray(t, dtype=np.float32)
    if a.ndim == 3 and t.ndim == 2:
        t = t[..., None]
    return a * (1.0 - t) + b * t


def color(hexstr):
    hexstr = hexstr.lstrip('#')
    return np.array([int(hexstr[i:i + 2], 16) / 255.0 for i in (0, 2, 4)], dtype=np.float32)


def grid_coords(size):
    y, x = np.mgrid[0:size, 0:size].astype(np.float32)
    u = (x + 0.5) / size
    v = (y + 0.5) / size
    return u, v


def pack_orm(ao, rough, metal, height=None):
    arr = np.empty(ao.shape + (3,), dtype=np.float32)
    arr[..., 0] = np.clip(ao, 0.0, 1.0)
    arr[..., 1] = np.clip(rough, 0.0, 1.0)
    arr[..., 2] = np.clip(metal, 0.0, 1.0)
    return np.clip(arr * 255.0, 0, 255).astype(np.uint8)


def to_albedo(rgb):
    return np.clip(rgb * 255.0, 0, 255).astype(np.uint8)


# ---------------------------------------------------------------- material recipes


def tex_av_steel(size, seed=11):
    u, v = grid_coords(size)
    hammer = fbm(u, v, 10, 10, 4, seed)
    dents_f1, dents_f2, _, _, _ = voronoi(u, v, 14, seed + 3, jitter=0.85)
    dents = np.clip(1.0 - dents_f1 * 2.6, 0.0, 1.0) ** 2
    grain = fbm(u, v, 96, 96, 2, seed + 7)
    brushed = fbm(u, v, 6, 120, 2, seed + 9)
    # Gothic etched filigree: interlocking lozenge/scroll lattice
    a = np.sin(TAU * (u * 7.0 + 0.35 * np.sin(TAU * v * 5.0)))
    b = np.sin(TAU * (v * 7.0 + 0.35 * np.sin(TAU * u * 5.0)))
    dot = np.abs(a * b)
    filigree = np.clip(1.0 - dot * 9.0, 0.0, 1.0)
    filigree = np.clip(filigree - 0.35 * fbm(u, v, 22, 22, 2, seed + 21), 0.0, 1.0)
    # Worn edge patches and rust/soot patina
    wear = np.clip((fbm(u, v, 6, 6, 4, seed + 31) - 0.60) * 4.0, 0.0, 1.0)
    patina = np.clip((fbm(u, v, 5, 5, 4, seed + 41) - 0.48) * 2.4, 0.0, 1.0) * (0.6 + 0.4 * grain)
    scratches = np.clip((ridged(u, v, 3, 64, 2, seed + 51) - 0.88) * 8.0, 0.0, 1.0)

    height = (0.40 * hammer + 0.32 * dents + 0.08 * grain + 0.06 * brushed
              - 0.20 * filigree - 0.08 * scratches - 0.06 * patina)
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    base = color('#313743')
    dark = color('#10131a')
    bright = color('#a2aab6')
    gold = color('#7f693c')
    rust = color('#34241b')
    rgb = np.broadcast_to(base, u.shape + (3,)).copy()
    rgb = mix(rgb, dark, np.clip(0.50 * (1.0 - height) + 0.30 * filigree, 0, 0.88))
    rgb = mix(rgb, rust, patina * 0.40)
    rgb = mix(rgb, bright, np.clip(wear * 0.62 + scratches * 0.50, 0, 0.8))
    rgb = mix(rgb, gold, filigree * 0.48)
    rgb *= (0.92 + 0.16 * grain[..., None])

    rough = 0.42 - 0.14 * wear - 0.08 * scratches + 0.16 * patina + 0.07 * (hammer - 0.5) + 0.05 * filigree
    metal = np.clip(0.96 - 0.35 * patina - 0.25 * filigree * 0.7, 0.35, 1.0)
    ao = np.clip(1.0 - 0.5 * np.clip(cavity(height, 4), 0, 1) - 0.35 * filigree, 0.3, 1.0)
    return to_albedo(rgb), normal_from_height(height, 4.0), pack_orm(ao, rough, metal)


def tex_av_brass(size, seed=23):
    u, v = grid_coords(size)
    hammer = fbm(u, v, 12, 12, 4, seed)
    grain = fbm(u, v, 110, 110, 2, seed + 5)
    f1, f2, rid, _, _ = voronoi(u, v, 18, seed + 9, jitter=0.9)
    edge = np.clip(1.0 - (f2 - f1) * 6.0, 0.0, 1.0)
    wear = np.clip((fbm(u, v, 8, 8, 4, seed + 13) - 0.5) * 3.5, 0.0, 1.0)
    patina = np.clip((1.0 - fbm(u, v, 9, 9, 4, seed + 19)) * 1.35 - 0.28, 0.0, 1.0)
    scratches = np.clip((ridged(u, v, 4, 70, 2, seed + 25) - 0.84) * 7.0, 0.0, 1.0)

    height = 0.45 * hammer + 0.25 * grain + 0.14 * edge - 0.16 * patina - 0.10 * scratches
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    base = color('#8a6c33')
    bright = color('#c7a45a')
    tarnish = color('#3a2d15')
    verdigris = color('#344a3e')
    rgb = np.broadcast_to(base, u.shape + (3,)).copy()
    rgb = mix(rgb, tarnish, patina * 0.62)
    rgb = mix(rgb, verdigris, np.clip(patina - 0.55, 0, 1) * 0.9)
    rgb = mix(rgb, bright, np.clip(wear * 0.55 + scratches * 0.45 + edge * 0.12, 0, 0.8))
    rgb *= (0.92 + 0.16 * grain[..., None])

    rough = 0.38 - 0.10 * wear + 0.22 * patina + 0.10 * (hammer - 0.5) + 0.08 * grain
    metal = np.clip(0.97 - 0.35 * patina, 0.4, 1.0)
    ao = np.clip(1.0 - 0.4 * np.clip(cavity(height, 4), 0, 1), 0.4, 1.0)
    return to_albedo(rgb), normal_from_height(height, 5.0), pack_orm(ao, rough, metal)


def tex_av_mail(size, seed=37):
    u, v = grid_coords(size)
    # Chainmail: brick-offset rings; each ring is a torus band.
    rings_x, rings_y = 26, 22
    pitch_x = 1.0 / rings_x
    pitch_y = 1.0 / rings_y
    best_r = np.full(u.shape, 9.0, dtype=np.float32)
    best_band = np.zeros(u.shape, dtype=np.float32)
    best_h = np.zeros(u.shape, dtype=np.float32)
    # Evaluate 2x2 neighborhood of ring centers (offset rows)
    for row in (0, 1):
        cy_row = np.floor(v * rings_y * 2.0 + row).astype(np.int32)
        for ox in (-1, 0, 1):
            pass
    # Simpler exact approach: two interleaved lattices
    height = np.zeros(u.shape, dtype=np.float32)
    ring_mask = np.zeros(u.shape, dtype=np.float32)
    for parity in (0, 1):
        # lattice offset by half pitch in x, half pitch in y for odd rows
        gx = u * rings_x - (0.5 if parity else 0.0)
        gy = v * rings_y * 0.5 - (0.25 if parity else 0.0)
        # Actually build rings on a brick lattice: row pitch = 0.5/rings_y, x pitch = 1/rings_x
        gy = v * rings_y * 2.0 * 0.5  # rows = rings_y*... keep simple below
    # Robust brick lattice implementation
    rows = 30
    cols = 22
    r_f1 = np.full(u.shape, 9.0, dtype=np.float32)
    r_h = np.zeros(u.shape, dtype=np.float32)
    for oy in (-1, 0, 1):
        for ox in (-1, 0, 1):
            row_f = np.floor(v * rows).astype(np.int32) + oy
            shift = (row_f % 2) * 0.5
            col_f = np.floor(u * cols - shift).astype(np.int32) + ox
            cxw = (col_f + shift + 0.5) / cols
            cyw = (row_f + 0.5) / rows
            dx = (u - cxw) * cols
            # ring radius ~0.42 cell, band half width 0.17 cell
            dy = (v - cyw) * rows
            d = np.sqrt(dx * dx + dy * dy)
            band_d = np.abs(d - 0.40)
            inside = band_d < 0.19
            hring = np.where(inside, np.sqrt(np.clip(1.0 - (band_d / 0.19) ** 2, 0.0, 1.0)), 0.0)
            better = hring > r_h
            r_h = np.where(better, hring, r_h)
            r_f1 = np.where(better, d, r_f1)
    rivet = np.clip(1.0 - np.abs(r_f1 - 0.40) * 9.0, 0.0, 1.0)
    grain = fbm(u, v, 90, 90, 2, seed + 3)
    patina = np.clip((fbm(u, v, 6, 6, 4, seed + 11) - 0.5) * 2.6, 0.0, 1.0)
    height = np.clip(0.8 * r_h + 0.12 * grain, 0, 1)
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    dark = color('#090a0d')
    base = color('#2b3038')
    bright = color('#7e8794')
    rust = color('#33201a')
    rgb = np.broadcast_to(dark, u.shape + (3,)).copy()
    rgb = mix(rgb, base, np.clip(r_h * 1.1, 0, 1))
    rgb = mix(rgb, bright, np.clip(r_h ** 3 * 0.85 + rivet * 0.25 * r_h, 0, 1))
    rgb = mix(rgb, rust, patina * 0.35 * r_h)
    rgb *= (0.88 + 0.24 * grain[..., None])
    rough = 0.42 + 0.18 * (1.0 - r_h) + 0.16 * patina + 0.06 * (grain - 0.5)
    metal = np.clip(0.62 + 0.33 * r_h, 0.3, 0.97)
    ao = np.clip(0.25 + 0.75 * r_h, 0.2, 1.0)
    return to_albedo(rgb), normal_from_height(height, 7.0), pack_orm(ao, rough, metal)


def tex_av_cloth(size, seed=53, palette=('quilted',)):
    u, v = grid_coords(size)
    weave_x = fbm(u, v, 180, 22, 2, seed)
    weave_y = fbm(u, v, 22, 180, 2, seed + 3)
    weave = 0.5 * weave_x + 0.5 * weave_y
    fuzz = fbm(u, v, 48, 48, 3, seed + 7)
    # quilted diamond puffs
    qs = 7.0
    qu = np.abs(np.sin(np.pi * (u * qs + v * qs)))
    qv = np.abs(np.sin(np.pi * (u * qs - v * qs)))
    seam = np.clip(1.0 - np.minimum(qu, qv) * 5.0, 0.0, 1.0)
    puff = (np.clip(np.sin(np.pi * np.clip(qu, 0, 1)), 0, 1) ** 0.6 *
            np.clip(np.sin(np.pi * np.clip(qv, 0, 1)), 0, 1) ** 0.6)
    dirt = fbm(u, v, 5, 5, 4, seed + 13)
    wear = np.clip((fbm(u, v, 9, 9, 4, seed + 17) - 0.5) * 2.4, 0, 1)

    if palette[0] == 'quilted':
        base = color('#211013')
        deep = color('#0c0607')
        thread = color('#3a2122')
        worn = color('#473130')
        height = 0.55 * puff + 0.18 * weave + 0.12 * fuzz - 0.35 * seam
        t_seam = np.clip(seam * 1.0, 0, 1)
    elif palette[0] == 'cloak':
        # draped coarse wool with vertical fold shading and frayed stains
        folds = 0.5 + 0.5 * np.sin(TAU * (u * 7.0 + 0.35 * fbm(u, v, 3, 2, 3, seed + 5)))
        base = color('#2a0c10')
        deep = color('#0a0405')
        thread = color('#49161c')
        worn = color('#3c1b1d')
        height = 0.25 * weave + 0.2 * fuzz + 0.25 * folds
        t_seam = np.clip((1.0 - folds) * 0.7, 0, 1)
    else:  # gambeson / skirt
        base = color('#23191c')
        deep = color('#0e0a0d')
        thread = color('#3c2a2c')
        worn = color('#564442')
        height = 0.55 * puff + 0.2 * weave + 0.1 * fuzz - 0.3 * seam
        t_seam = np.clip(seam, 0, 1)

    height = 0.55 + (height - 0.55)
    hn = (height - height.min()) / (height.max() - height.min() + 1e-6)
    rgb = np.broadcast_to(base, u.shape + (3,)).copy()
    rgb = mix(rgb, deep, np.clip(t_seam * 0.8 + (1.0 - dirt) * 0.45, 0, 0.92))
    rgb = mix(rgb, worn, wear * (0.26 if palette[0] == 'cloak' else 0.36))
    rgb = mix(rgb, thread, np.clip(weave - 0.55, 0, 1) * 0.4)
    rgb *= (0.86 + 0.28 * fuzz[..., None])

    rough = 0.86 + 0.08 * (fuzz - 0.5) - 0.06 * wear
    metal = np.zeros_like(rough) + 0.0
    ao = np.clip(1.0 - 0.5 * np.clip(cavity(hn, 4), 0, 1), 0.35, 1.0)
    return to_albedo(rgb), normal_from_height(hn, 4.0), pack_orm(ao, rough, metal)


def tex_av_cloak(size, seed=61):
    return tex_av_cloth(size, seed=seed, palette=('cloak',))


def tex_av_leather(size, seed=67):
    u, v = grid_coords(size)
    f1, f2, rid, dx, dy = voronoi(u, v, 34, seed, jitter=0.95)
    grain = np.clip((f2 - f1) * 5.0, 0, 1)
    creases = ridged(u, v, 6, 14, 3, seed + 5)
    crease = np.clip((1.0 - creases) * 1.8 - 0.65, 0.0, 1.0)
    pores = np.clip((fbm(u, v, 140, 140, 2, seed + 11) - 0.66) * 5.0, 0, 1)
    wear = np.clip((fbm(u, v, 8, 8, 4, seed + 17) - 0.5) * 3.0, 0, 1)
    h = 0.55 * grain + 0.14 * fbm(u, v, 26, 26, 3, seed + 23) - 0.28 * crease - 0.14 * pores
    height = (h - h.min()) / (h.max() - h.min() + 1e-6)

    base = color('#2a1a12')
    dark = color('#0f0906')
    worn = color('#5c4130')
    rgb = np.broadcast_to(base, u.shape + (3,)).copy()
    rgb = mix(rgb, dark, np.clip(crease * 0.7 + (1.0 - grain) * 0.35, 0, 0.9))
    rgb = mix(rgb, worn, wear * 0.45)
    rgb *= (0.86 + 0.28 * fbm(u, v, 70, 70, 2, seed + 29)[..., None])
    rough = 0.62 - 0.16 * wear + 0.16 * (1.0 - grain) + 0.08 * pores
    metal = np.zeros_like(rough) + 0.02
    ao = np.clip(1.0 - 0.45 * np.clip(cavity(height, 3), 0, 1) - 0.2 * crease, 0.35, 1.0)
    return to_albedo(rgb), normal_from_height(height, 4.5), pack_orm(ao, rough, metal)


def tex_av_plume(size, seed=71):
    u, v = grid_coords(size)
    strands = fbm(u, v, 70, 3, 3, seed)
    strands2 = fbm(u, v, 150, 5, 2, seed + 7)
    flow = fbm(u, v, 5, 3, 3, seed + 13)
    tips = np.clip((fbm(u, v, 4, 9, 3, seed + 19) - 0.42) * 2.6, 0, 1)
    height = 0.6 * strands + 0.25 * strands2 + 0.15 * flow
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    ivory = color('#8b8273')
    ash = color('#4c4741')
    dark = color('#1c1817')
    crimson = color('#531a1b')
    rgb = np.broadcast_to(ivory, u.shape + (3,)).copy()
    rgb = mix(rgb, ash, np.clip(0.55 * (1.0 - strands), 0, 0.85))
    rgb = mix(rgb, dark, np.clip(0.55 * (1.0 - strands2), 0, 0.9))
    rgb = mix(rgb, crimson, np.clip(tips * 0.55 + (1.0 - flow) * 0.22, 0, 0.8))
    rgb *= (0.86 + 0.30 * strands[..., None])
    rough = 0.58 + 0.16 * (1.0 - strands) - 0.08 * tips
    metal = np.zeros_like(rough)
    ao = np.clip(1.0 - 0.5 * (1.0 - height), 0.35, 1.0)
    return to_albedo(rgb), normal_from_height(height, 6.0), pack_orm(ao, rough, metal)


def tex_sword_steel(size, seed=83):
    u, v = grid_coords(size)
    brushed = fbm(u, v, 150, 4, 3, seed)  # fine directional polish along the blade
    brushed2 = fbm(u, v, 4, 48, 2, seed + 5)
    hammer = fbm(u, v, 8, 18, 3, seed + 11)
    f1, f2, _, _, _ = voronoi(u, v, 18, seed + 17, jitter=0.9, cells_y=30)
    dents = np.clip(1.0 - f1 * 3.0, 0, 1) ** 2
    nicks = np.clip((ridged(u, v, 4, 36, 2, seed + 23) - 0.90) * 10.0, 0, 1)
    wear = np.clip((fbm(u, v, 6, 12, 4, seed + 29) - 0.55) * 2.4, 0, 1)
    runes = np.clip(1.0 - np.abs(np.sin(TAU * (v * 10.0 + 0.22 * np.sin(TAU * u * 6.0)))) * 9.0, 0, 1)
    runes *= np.clip((fbm(u, v, 3, 6, 2, seed + 31) - 0.35) * 3.0, 0, 1)

    height = 0.16 * blur(brushed, 1) + 0.30 * hammer + 0.06 * dents - 0.08 * nicks - 0.14 * runes
    height = blur((height - height.min()) / (height.max() - height.min() + 1e-6), 1)

    base = color('#353a44')
    bright = color('#a4adba')
    dark = color('#151920')
    gold = color('#806a3c')
    rgb = np.broadcast_to(base, u.shape + (3,)).copy()
    rgb = mix(rgb, dark, np.clip(0.32 * (1.0 - brushed) + 0.10 * dents, 0, 0.45))
    rgb = mix(rgb, bright, np.clip(wear * 0.55 + brushed * 0.28 + nicks * 0.45, 0, 0.8))
    rgb = mix(rgb, gold, runes * 0.5)
    rgb *= (0.94 + 0.12 * brushed2[..., None])
    rough = 0.28 - 0.08 * wear + 0.06 * (hammer - 0.5) + 0.04 * brushed + 0.08 * runes
    metal = np.clip(0.98 - 0.2 * runes, 0.6, 1.0)
    ao = np.clip(1.0 - 0.35 * np.clip(cavity(height, 3), 0, 1) - 0.25 * runes, 0.4, 1.0)
    return to_albedo(rgb), normal_from_height(height, 2.2), pack_orm(ao, rough, metal)


def tex_sword_leather(size, seed=97):
    u, v = grid_coords(size)
    # Diagonal cord-wrap ridges across the grip
    wrap = np.abs(np.sin(np.pi * (v * 34.0 + u * 2.0)))
    wrap = np.clip(wrap, 0, 1) ** 0.7
    grain_f1, grain_f2, _, _, _ = voronoi(u, v, 44, seed, jitter=0.95)
    grain = np.clip((grain_f2 - grain_f1) * 5.0, 0, 1)
    fuzz = fbm(u, v, 80, 20, 3, seed + 5)
    height = 0.62 * wrap + 0.22 * grain + 0.16 * fuzz
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    base = color('#33201a')
    dark = color('#100908')
    worn = color('#70503c')
    rgb = np.broadcast_to(base, u.shape + (3,)).copy()
    rgb = mix(rgb, dark, np.clip(1.0 - wrap * 0.9, 0, 0.85))
    rgb = mix(rgb, worn, np.clip(grain * 0.35 + wrap * 0.25, 0, 0.8))
    rgb *= (0.88 + 0.24 * fuzz[..., None])
    rough = 0.66 + 0.14 * (1.0 - wrap) - 0.08 * grain
    metal = np.zeros_like(rough)
    ao = np.clip(1.0 - 0.5 * np.clip(cavity(height, 3), 0, 1), 0.35, 1.0)
    return to_albedo(rgb), normal_from_height(height, 6.0), pack_orm(ao, rough, metal)


def tex_wy_hide(size, seed=101):
    u, v = grid_coords(size)
    # Large cracked obsidian hide plates + micro scales
    f1, f2, rid, dx, dy = voronoi(u, v, 15, seed, jitter=0.9)
    edge = np.clip((f2 - f1) * 3.6, 0.0, 1.0)
    dome = np.clip(1.0 - (f1 * 1.72) ** 2, 0.0, 1.0)
    scale_h = (edge ** 0.55) * (0.50 + 0.50 * dome)
    f1b, f2b, rv2, _, _ = voronoi(u, v, 44, seed + 7, jitter=0.95)
    micro = np.clip((f2b - f1b) * 4.0, 0, 1) * 0.5
    wrinkle = fbm(u, v, 14, 8, 4, seed + 13)
    folds = ridged(u, v, 4, 5, 3, seed + 19)
    height = 0.56 * scale_h + 0.15 * micro + 0.16 * wrinkle + 0.13 * folds
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    # Narrow crimson veins tracing a branching vascular network + scale seams
    vein_a = np.clip(1.0 - np.abs(fbm(u, v, 4, 3, 4, seed + 31) - 0.5) * 36.0, 0.0, 1.0)
    vein_b = np.clip((ridged(u, v, 3, 5, 3, seed + 37) - 0.86) * 9.0, 0.0, 1.0)
    veins_raw = np.clip(vein_a * 0.9 + vein_b * 0.75, 0, 1)
    veins = np.clip(veins_raw * (0.25 + 0.75 * (1.0 - edge) ** 3), 0.0, 1.0)
    crack = np.clip(1.0 - edge, 0.0, 1.0) ** 1.4

    charcoal = color('#202126')
    ash = color('#474a52')
    black = color('#07070a')
    crimson = color('#741819')
    ember = color('#b83a24')
    rgb = np.broadcast_to(charcoal, u.shape + (3,)).copy()
    rgb = mix(rgb, black, np.clip(crack * 0.80, 0, 0.88))
    rgb = mix(rgb, ash, np.clip(dome * edge * 0.42 + (fbm(u, v, 9, 9, 3, seed + 41) - 0.50) * 0.40, 0, 0.62))
    rgb = mix(rgb, crimson, np.clip(veins * 0.86, 0, 0.82))
    rgb = mix(rgb, ember, np.clip((veins_raw - 0.78) * 3.0, 0, 1) * 0.35)
    rgb *= (0.88 + 0.20 * wrinkle[..., None])

    rough = 0.62 - 0.22 * edge * dome + 0.16 * crack + 0.08 * (wrinkle - 0.5)
    metal = np.clip(0.08 + 0.14 * edge * dome - 0.06 * veins, 0.0, 0.28)
    ao = np.clip(1.0 - 0.68 * crack - 0.25 * (1.0 - dome), 0.18, 1.0)
    return to_albedo(rgb), normal_from_height(height, 8.0), pack_orm(ao, rough, metal)


def tex_wy_obsidian(size, seed=131):
    u, v = grid_coords(size)
    f1, f2, rid, dx, dy = voronoi(u, v, 11, seed, jitter=0.95)
    edge = np.clip((f2 - f1) * 5.6, 0.0, 1.0)
    facet_h = np.clip(1.0 - f1 * 1.15, 0.0, 1.0) + 0.28 * (rid - 0.5)
    cracks = np.clip(1.0 - edge, 0.0, 1.0) ** 3.0
    crack_fine = np.clip((ridged(u, v, 7, 7, 3, seed + 11) - 0.90) * 10.0, 0, 1)
    flow = fbm(u, v, 10, 10, 3, seed + 17)
    height = 0.52 * facet_h + 0.22 * flow - 0.30 * cracks - 0.12 * crack_fine
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    obsidian = color('#0b0c11')
    blue = color('#1d2434')
    ember = color('#8c1c16')
    ember_b = color('#d24a2a')
    rgb = np.broadcast_to(obsidian, u.shape + (3,)).copy()
    rgb = mix(rgb, blue, np.clip(facet_h * 0.66, 0, 0.82))
    rgb = mix(rgb, ember, np.clip(cracks * 0.42 + crack_fine * 0.16, 0, 0.58))
    rgb = mix(rgb, ember_b, np.clip((cracks - 0.72) * 1.8, 0, 1) * 0.25)
    rough = 0.13 + 0.16 * cracks + 0.12 * (flow - 0.5) + 0.05 * crack_fine
    metal = np.clip(0.32 - 0.2 * cracks, 0.0, 0.5)
    ao = np.clip(1.0 - 0.5 * cracks - 0.15 * (1.0 - facet_h), 0.3, 1.0)
    return to_albedo(rgb), normal_from_height(height, 8.5), pack_orm(ao, rough, metal)


def tex_wy_bone(size, seed=151):
    u, v = grid_coords(size)
    grain = fbm(u, v, 40, 5, 4, seed)
    grain2 = fbm(u, v, 9, 60, 3, seed + 7)
    pores = np.clip((fbm(u, v, 120, 120, 2, seed + 13) - 0.68) * 6.0, 0, 1)
    cracks_h = ridged(u, v, 6, 22, 3, seed + 19)
    cracks = np.clip((1.0 - cracks_h) * 2.2 - 0.80, 0.0, 1.0)
    stains = fbm(u, v, 5, 5, 4, seed + 25)
    height = 0.40 * grain + 0.26 * grain2 + 0.2 * cracks_h - 0.22 * cracks - 0.16 * pores
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    bone = color('#948a72')
    ivory = color('#bdb296')
    dark = color('#3d3325')
    crimson = color('#5e1c18')
    rgb = np.broadcast_to(bone, u.shape + (3,)).copy()
    rgb = mix(rgb, ivory, np.clip((grain - 0.45) * 1.4, 0, 0.65))
    rgb = mix(rgb, dark, np.clip(cracks * 0.85 + (0.5 - grain2) * 0.75 + pores * 0.5, 0, 0.88))
    rgb = mix(rgb, crimson, np.clip((stains - 0.52) * 2.4, 0, 1) * 0.5)
    rough = 0.44 + 0.20 * (1.0 - grain) + 0.16 * cracks + 0.08 * pores
    metal = np.zeros_like(rough)
    ao = np.clip(1.0 - 0.5 * cracks - 0.2 * pores, 0.3, 1.0)
    return to_albedo(rgb), normal_from_height(height, 5.0), pack_orm(ao, rough, metal)


def tex_wy_wing(size, seed=171):
    u, v = grid_coords(size)
    prim = np.clip(1.0 - np.abs(fbm(u, v, 4, 3, 4, seed) - 0.5) * 20.0, 0.0, 1.0)
    prim2 = np.clip(1.0 - np.abs(fbm(u, v, 6, 8, 3, seed + 7) - 0.5) * 26.0, 0.0, 1.0)
    f1, f2, rid, dx, dy = voronoi(u, v, 14, seed + 13, jitter=0.85)
    web = np.clip(1.0 - (f2 - f1) * 7.0, 0.0, 1.0)
    web2 = np.clip(1.0 - (f2 - f1) * 15.0, 0.0, 1.0)
    veins = np.clip(prim * 0.95 + prim2 * 0.5 + web * 0.42 + web2 * 0.25, 0.0, 1.0)
    wrinkles = fbm(u, v, 14, 10, 4, seed + 19)
    fine = fbm(u, v, 60, 60, 2, seed + 23)
    height = 0.42 * veins + 0.30 * wrinkles + 0.14 * fine + 0.14 * web2
    height = (height - height.min()) / (height.max() - height.min() + 1e-6)

    membrane = color('#3e131a')
    pale = color('#7a2628')
    dark = color('#10070a')
    vein_col = color('#070406')
    ember = color('#9c261d')
    rgb = np.broadcast_to(membrane, u.shape + (3,)).copy()
    rgb = mix(rgb, pale, np.clip((wrinkles - 0.45) * 1.7, 0, 0.75))
    rgb = mix(rgb, ember, np.clip((veins - 0.60) * 1.2, 0, 0.45))
    rgb = mix(rgb, vein_col, np.clip(prim * 0.9 + prim2 * 0.5 + web * 0.55, 0, 0.94))
    rgb = mix(rgb, dark, np.clip((0.5 - wrinkles) * 1.4, 0, 0.7))
    rgb *= (0.88 + 0.24 * fine[..., None])
    rough = 0.60 + 0.16 * (wrinkles - 0.5) + 0.12 * prim - 0.06 * veins
    metal = np.zeros_like(rough) + 0.0
    ao = np.clip(1.0 - 0.45 * np.clip(cavity(height, 4), 0, 1) - 0.25 * prim, 0.3, 1.0)
    return to_albedo(rgb), normal_from_height(height, 5.5), pack_orm(ao, rough, metal)


# Material library: (recipe, extra glTF options)
MATERIAL_LIBRARY = {
    # Ashen Vanguard
    'av_steel':        {'recipe': tex_av_steel},
    'av_brass':        {'recipe': tex_av_brass},
    'av_mail':         {'recipe': tex_av_mail},
    'av_gambeson':     {'recipe': lambda s, seed=53: tex_av_cloth(s, seed, ('quilted',))},
    'av_cloth_dark':   {'recipe': lambda s, seed=73: tex_av_cloth(s, seed, ('gambeson',))},
    'av_leather':      {'recipe': tex_av_leather},
    'av_plume':        {'recipe': tex_av_plume},
    # Cloak (separate GLB)
    'av_cloak':        {'recipe': tex_av_cloak, 'double_sided': True},
    # Greatsword (separate GLB)
    'sword_steel':     {'recipe': tex_sword_steel},
    'sword_brass':     {'recipe': lambda s, seed=113: tex_av_brass(s, seed)},
    'sword_leather':   {'recipe': tex_sword_leather},
    # Abyssal Stag-Wyvern
    'wy_hide':         {'recipe': tex_wy_hide},
    'wy_obsidian':     {'recipe': tex_wy_obsidian},
    'wy_bone':         {'recipe': tex_wy_bone},
    'wy_wing':         {'recipe': tex_wy_wing, 'double_sided': True},
    'wy_eye':          {'recipe': tex_wy_obsidian, 'share_textures_with': 'wy_obsidian',
                         'emissive': [1.0, 0.20, 0.015, 0.8], 'double_sided': False},
}


def bake_material(name, tex_dir, size=1024):
    spec = MATERIAL_LIBRARY[name]
    ensure = os.makedirs(tex_dir, exist_ok=True)
    paths = {}
    if 'share_textures_with' in spec:
        base = spec['share_textures_with']
        for kind in ('albedo', 'normal', 'orm'):
            paths[kind] = os.path.join(tex_dir, f'{base}_{kind}.png')
        return paths
    alb, nrm, orm = spec['recipe'](size)
    paths['albedo'] = write_png(os.path.join(tex_dir, f'{name}_albedo.png'), alb)
    paths['normal'] = write_png(os.path.join(tex_dir, f'{name}_normal.png'), nrm)
    paths['orm'] = write_png(os.path.join(tex_dir, f'{name}_orm.png'), orm)
    return paths


def bake_all(tex_dir, material_names=None, size=1024, verbose=True):
    ensure_dir(tex_dir)
    names = material_names or list(MATERIAL_LIBRARY.keys())
    lib = {}
    for nm in names:
        if verbose:
            print(f'[bake_pbr] baking {nm} @ {size}px ...', flush=True)
        paths = bake_material(nm, tex_dir, size)
        spec = MATERIAL_LIBRARY[nm]
        lib[nm] = {
            'albedo': paths['albedo'],
            'normal': paths['normal'],
            'orm': paths['orm'],
            'emissive': spec.get('emissive'),
            'double_sided': spec.get('double_sided', False),
            'size': png_size(paths['albedo']),
        }
    with open(os.path.join(tex_dir, 'material_library.json'), 'w', encoding='utf-8') as fh:
        json.dump(lib, fh, indent=1)
    return lib


def ensure_dir(path):
    if not os.path.isdir(path):
        os.makedirs(path, exist_ok=True)


# ---------------------------------------------------------------- GLB embedding


def read_glb(path):
    with open(path, 'rb') as fh:
        data = fh.read()
    magic, version, length = struct.unpack('<III', data[:12])
    assert magic == 0x46546C67 and version == 2, 'not a glb 2.0 file'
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
    return doc, bytearray(binary)


def write_glb(path, doc, binary):
    json_bytes = json.dumps(doc, separators=(',', ':'), ensure_ascii=False).encode('utf-8')
    while len(json_bytes) % 4:
        json_bytes += b' '
    while len(binary) % 4:
        binary.append(0)
    total = 12 + 8 + len(json_bytes) + 8 + len(binary)
    with open(path, 'wb') as fh:
        fh.write(struct.pack('<III', 0x46546C67, 2, total))
        fh.write(struct.pack('<II', len(json_bytes), 0x4E4F534A))
        fh.write(json_bytes)
        fh.write(struct.pack('<II', len(binary), 0x004E4942))
        fh.write(bytes(binary))


def embed_textures_in_glb(glb_path, lib, socket_names=None, verbose=True):
    """Replace materials with our PBR definitions and embed the PNG bytes."""
    doc, binary = read_glb(glb_path)
    doc.setdefault('samplers', [])
    if not doc['samplers']:
        doc['samplers'].append({'magFilter': 9729, 'minFilter': 9987, 'wrapS': 10497, 'wrapT': 10497})
    doc.setdefault('images', [])
    doc.setdefault('textures', [])
    doc.setdefault('bufferViews', [])
    doc['buffers'] = doc.get('buffers') or [{'byteLength': 0}]

    def add_image(png_path, name):
        with open(png_path, 'rb') as fh:
            png = fh.read()
        while len(binary) % 4:
            binary.append(0)
        off = len(binary)
        binary.extend(png)
        bv_idx = len(doc['bufferViews'])
        doc['bufferViews'].append({'buffer': 0, 'byteOffset': off, 'byteLength': len(png)})
        img_idx = len(doc['images'])
        doc['images'].append({'bufferView': bv_idx, 'mimeType': 'image/png', 'name': name})
        tex_idx = len(doc['textures'])
        doc['textures'].append({'sampler': 0, 'source': img_idx, 'name': name})
        return tex_idx

    tex_cache = {}
    for mat in doc.get('materials', []):
        name = mat.get('name', '')
        base_name = name
        # Blender may suffix duplicated material names
        if base_name not in lib:
            for cand in lib:
                if base_name.startswith(cand):
                    base_name = cand
                    break
        if base_name not in lib:
            if verbose:
                print(f'[glb] warning: no texture lib entry for material {name!r}')
            continue
        entry = lib[base_name]
        share = MATERIAL_LIBRARY.get(base_name, {}).get('share_textures_with', base_name)
        tex_idx = {}
        for kind in ('albedo', 'normal', 'orm'):
            key = (share, kind)
            if key not in tex_cache:
                tex_cache[key] = add_image(entry[kind], f'{share}_{kind}')
            tex_idx[kind] = tex_cache[key]
        new_mat = {
            'name': name,
            'pbrMetallicRoughness': {
                'baseColorFactor': [1.0, 1.0, 1.0, 1.0],
                'baseColorTexture': {'index': tex_idx['albedo'], 'texCoord': 0},
                'metallicFactor': 1.0,
                'roughnessFactor': 1.0,
                'metallicRoughnessTexture': {'index': tex_idx['orm'], 'texCoord': 0},
            },
            'normalTexture': {'index': tex_idx['normal'], 'texCoord': 0, 'scale': 1.0},
            'occlusionTexture': {'index': tex_idx['orm'], 'texCoord': 0, 'strength': 1.0},
            'doubleSided': bool(entry.get('double_sided', False)),
            'alphaMode': 'OPAQUE',
        }
        emissive = entry.get('emissive')
        if emissive:
            new_mat['emissiveFactor'] = [emissive[0], emissive[1], emissive[2]]
            if emissive[3] != 1.0:
                new_mat['extensions'] = {'KHR_materials_emissive_strength': {'emissiveStrength': float(emissive[3])}}
        mat.clear()
        mat.update(new_mat)

    # Guarantee extras.nocturne_socket on socket nodes
    if socket_names:
        for node in doc.get('nodes', []):
            if node.get('name') in socket_names:
                ex = node.setdefault('extras', {})
                ex['nocturne_socket'] = True

    doc['buffers'][0]['byteLength'] = len(binary)
    doc.setdefault('asset', {})['generator'] = 'Nocturne Character Forge (Blender 5.3 + bake_pbr)'
    write_glb(glb_path, doc, binary)
    return glb_path


if __name__ == '__main__':
    import sys
    out = sys.argv[sys.argv.index('--') + 1] if '--' in sys.argv else '/tmp/opencode/tex'
    size = int(sys.argv[sys.argv.index('--') + 2]) if '--' in sys.argv and len(sys.argv) > sys.argv.index('--') + 2 else 512
    bake_all(out, size=size)
