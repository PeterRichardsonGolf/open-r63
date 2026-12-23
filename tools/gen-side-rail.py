#!/usr/bin/env python3
"""Generate the 45 degree side rail of the backup irons for SmartTarget: one mesh per gun and their texture.

Our own work, drawn from numbers: a slotted accessory rail that runs under the arms of the rear and the front
sight, with a clamp to the gun's top rail and a bolt. The lengths come from the sights' places in
SmartTargetIrons.uc, so the two cannot drift apart; `--check` says whether the meshes on disk fit them.

Axes and units are the sight bone's: X to the muzzle, Y right, Z up, the origin where the rear sight is put. In the
rail's own cross-section `w` runs across the rail (right and down) and `u` up out of it (right and up).

The compiler imports the meshes with `#exec NEW StaticMesh` (see docs/re/static-mesh-import.md).

Usage: python3 tools/gen-side-rail.py [--check] [mods-src/smart-target]
"""

import math
import random
import re
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "mods-src/smart-target"
S = math.sqrt(0.5)

# Where the sights' arms stand on the rail, from each sight's own place.
REAR_ARM = (-9.2, -6.85)
FRONT_ARM = (1.1, 3.1)
# Mesh name, the gun in SmartTargetIrons.uc, and the middle of the clamp from the rear sight: just ahead of an
# EXPS, where both guns still have their top rail.
GUNS = [("SideRailAKM", "R6AKM.", 1.75), ("SideRailSaiga", "R6AKSU.", 2.1)]

# The rail's cross-section: its middle, top and bottom, half widths of the toothed head and of the body.
MID, TOP, BOTTOM = 4.32, -0.18, -0.82
HEAD, BODY = 0.56, 0.40
PITCH, SLOT, DEPTH = 0.855, 0.45, 0.15
BEVEL = 0.11

SIZE = 256
# Texels of the texture's rows: the teeth and top, the sides with their pockets, the clamp, bolt heads and ends.
ROWS = {"top": (0, 64), "side": (64, 128), "clamp": (128, 192), "bolt": (192, 256)}
# The rows repeat along the rail every six teeth.
REPEAT = 6 * PITCH


class Mesh:
    def __init__(self):
        self.faces = []  # (points, texture places, smoothing group)
        self.ways = []  # the directions faces look: each is a smoothing group, so every edge stays an edge
        self.first = 0.0  # where the first tooth starts: the picture's teeth start there too

    def face(self, points, uv, group):
        """A flat convex face, its points clockwise as seen from outside."""
        self.faces.append((points, uv, group))

    def triangles(self):
        return sum(len(p) - 2 for p, _, _ in self.faces)


def place(x, w, u):
    return (x, (w + u) * S, (u - w) * S)


def sub(a, b):
    return tuple(p - q for p, q in zip(a, b))


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def dot(a, b):
    return sum(p * q for p, q in zip(a, b))


def row(name, v):
    a, b = ROWS[name]
    return (a + 1.5 + v * (b - a - 3)) / SIZE


def flat(mesh, points, uv, out):
    """Adds a face, turned so that it looks along `out`."""
    n = cross(sub(points[1], points[0]), sub(points[2], points[0]))
    # The game wants the points clockwise from outside.
    if dot(n, out) > 0:
        points, uv = points[::-1], uv[::-1]
    size = math.sqrt(dot(out, out))
    way = tuple(round(c / size, 2) for c in out)
    if way not in mesh.ways:
        mesh.ways.append(way)
    mesh.face(points, uv, 1 + mesh.ways.index(way))


def prism(mesh, outline, x0, x1, bands, caps=(True, True), cap_row="bolt", to=place):
    """An outline extruded along X. `bands`: for each edge its texture row and the places of its two ends in it, or
    None for no face. The outline runs counterclockwise with `w` to the right and `u` up."""
    n = len(outline)
    for i in range(n):
        if bands[i] is None:
            continue
        name, va, vb = bands[i]
        a, b = outline[i], outline[(i + 1) % n]
        points = [to(x0, *a), to(x1, *a), to(x1, *b), to(x0, *b)]
        t0, t1 = (x0 - mesh.first) / REPEAT, (x1 - mesh.first) / REPEAT
        uv = [(t0, row(name, va)), (t1, row(name, va)), (t1, row(name, vb)), (t0, row(name, vb))]
        out = sub(to(0, b[1] - a[1], a[0] - b[0]), to(0, 0, 0))
        flat(mesh, points, uv, out)
    ws, us = [p[0] for p in outline], [p[1] for p in outline]
    size = max(max(ws) - min(ws), max(us) - min(us))
    for x, wanted, side in ((x0, caps[0], -1), (x1, caps[1], 1)):
        if wanted:
            points = [to(x, *p) for p in outline]
            uv = [(0.5 + (p[0] - min(ws)) / size * 0.2, row(cap_row, 0.1 + 0.8 * (p[1] - min(us)) / size)) for p in outline]
            flat(mesh, points, uv, (side, 0, 0))


def bolt(mesh, x, w, u, radius, height):
    """A six-sided bolt head standing out of the rail's side at (x, w, u)."""
    ring = [(math.cos(math.radians(60 * i)), math.sin(math.radians(60 * i))) for i in range(6)]

    def at(c, s, h, r):
        return place(x + c * r, w + h, u + s * r)

    up = place(0, 1, 0)
    top = [at(c, s, height, radius * 0.86) for c, s in ring]
    foot = [at(c, s, 0, radius) for c, s in ring]
    half = (ROWS["bolt"][1] - ROWS["bolt"][0]) / 2 / SIZE
    middle = (0.125, (ROWS["bolt"][0] / SIZE) + half)
    face_uv = [(middle[0] + c * half * 0.8, middle[1] + s * half * 0.8) for c, s in ring]
    flat(mesh, top, face_uv, up)
    for i in range(6):
        j = (i + 1) % 6
        c, s = (ring[i][0] + ring[j][0]) / 2, (ring[i][1] + ring[j][1]) / 2
        out = sub(at(c, s, 0, 1), at(0, 0, 0, 1))
        uv = [(0.3, row("bolt", 0.2)), (0.36, row("bolt", 0.2)), (0.36, row("bolt", 0.5)), (0.3, row("bolt", 0.5))]
        flat(mesh, [foot[i], foot[j], top[j], top[i]], uv, out)


def rail(rear, front, clamp_at):
    """The rail for a gun with its sights at these places."""
    m = Mesh()
    start = REAR_ARM[0] + 0.3
    end = front[0] - rear[0] + FRONT_ARM[1] - 0.05
    neck = TOP - DEPTH
    count = int((end - start + SLOT) / PITCH)
    x = m.first = (start + end - count * PITCH + SLOT) / 2
    # The body: from the bottom of the slots down, with the undercut of an accessory rail.
    left, right, low = MID - BODY, MID + BODY, BOTTOM + 0.08
    outline = [
        (left, low), (left + 0.08, BOTTOM), (right - 0.08, BOTTOM), (right, low), (right, neck - 0.28),
        (MID + HEAD, neck - 0.10), (MID + HEAD, neck), (MID - HEAD, neck), (MID - HEAD, neck - 0.10), (left, neck - 0.28),
    ]
    side = [
        ("side", 0.98, 0.94), ("clamp", 0.2, 0.8), ("side", 0.94, 0.98), ("side", 0.94, 0.30), ("side", 0.24, 0.06),
        ("side", 0.06, 0.0), ("top", 0.70, 0.98), ("side", 0.0, 0.06), ("side", 0.06, 0.24), ("side", 0.30, 0.94),
    ]
    prism(m, outline, start, end, side)
    # The teeth: whole ones, in the middle of the rail's length.
    for _ in range(count):
        tooth = [
            (MID - HEAD, neck), (MID + HEAD, neck), (MID + HEAD, TOP - BEVEL),
            (MID + HEAD - BEVEL, TOP), (MID - HEAD + BEVEL, TOP), (MID - HEAD, TOP - BEVEL),
        ]
        bands = [
            None, ("top", 0.60, 0.66), ("top", 0.52, 0.60),
            ("top", 0.10, 0.52), ("top", 0.02, 0.10), ("top", 0.66, 0.60),
        ]
        prism(m, tooth, x, x + PITCH - SLOT, bands, cap_row="top")
        x += PITCH
    # The clamp: a jaw on the right edge of the gun's top rail, an arm out to the rail's body.
    bone = lambda x, y, z: (x, y, z)
    jaw = [(0.62, -4.16), (1.25, -4.24), (2.15, -4.38), (2.84, -3.95), (2.52, -3.62),
           (2.22, -3.30), (0.98, -3.42), (0.94, -3.74), (0.62, -4.03)]
    bands = [("clamp", 0.9, 0.8), ("clamp", 0.8, 0.6), ("clamp", 0.6, 0.35), None, None,
             ("clamp", 0.05, 0.35), ("clamp", 0.35, 0.45), ("clamp", 0.45, 0.55), ("clamp", 0.55, 0.6)]
    prism(m, jaw, clamp_at - 0.48, clamp_at + 0.48, bands, cap_row="clamp", to=bone)
    # Bolts: two through the rail's side into the clamp, one at each end where the sights' arms stand.
    for bx in (clamp_at - 0.22, clamp_at + 0.22, start + 3.2, end - 2.9):
        bolt(m, bx, MID + BODY, BOTTOM + 0.17, 0.13, 0.07)
    return m


def ase(mesh, name):
    """The mesh as an ASCII scene, as the compiler's importer reads it. It turns X round, and the faces with it."""
    points, corners, faces = [], [], []
    seen_p, seen_c = {}, {}

    def index(seen, items, item):
        if item not in seen:
            seen[item] = len(items)
            items.append(item)
        return seen[item]

    for pts, uv, group in mesh.faces:
        p = [index(seen_p, points, tuple(round(c, 4) + 0.0 for c in (-q[0], q[1], q[2]))) for q in pts]
        t = [index(seen_c, corners, (round(a, 5), round(1 - b, 5))) for a, b in uv]
        for i in range(1, len(p) - 1):
            faces.append(((p[0], p[i], p[i + 1]), (t[0], t[i], t[i + 1]), group))
    out = ["*3DSMAX_ASCIIEXPORT\t200", '*COMMENT "tools/gen-side-rail.py"', "*MATERIAL_LIST {", "\t*MATERIAL_COUNT 1", "\t*MATERIAL 0 {",
           '\t\t*MATERIAL_NAME "SideRailSkin"', '\t\t*MATERIAL_CLASS "Standard"', "\t\t*MAP_DIFFUSE {", '\t\t\t*MAP_CLASS "Bitmap"',
           '\t\t\t*BITMAP "\\SideRailSkin.bmp"', "\t\t\t*UVW_U_TILING 1.0000", "\t\t\t*UVW_V_TILING 1.0000", "\t\t}", "\t}", "}",
           "*GEOMOBJECT {", f'\t*NODE_NAME "{name}"', "\t*MESH {", "\t\t*TIMEVALUE 0", f"\t\t*MESH_NUMVERTEX {len(points)}",
           f"\t\t*MESH_NUMFACES {len(faces)}", "\t\t*MESH_VERTEX_LIST {"]
    out += [f"\t\t\t*MESH_VERTEX {i}\t{a:.4f}\t{b:.4f}\t{c:.4f}" for i, (a, b, c) in enumerate(points)]
    out += ["\t\t}", "\t\t*MESH_FACE_LIST {"]
    out += [f"\t\t\t*MESH_FACE {i}:    A: {a} B: {b} C: {c} AB: 1 BC: 1 CA: 1\t *MESH_SMOOTHING {g} \t*MESH_MTLID 0" for i, ((a, b, c), _, g) in enumerate(faces)]
    out += ["\t\t}", f"\t\t*MESH_NUMTVERTEX {len(corners)}", "\t\t*MESH_TVERTLIST {"]
    out += [f"\t\t\t*MESH_TVERT {i}\t{a:.5f}\t{b:.5f}\t0.0000" for i, (a, b) in enumerate(corners)]
    out += ["\t\t}", f"\t\t*MESH_NUMTVFACES {len(faces)}", "\t\t*MESH_TFACELIST {"]
    out += [f"\t\t\t*MESH_TFACE {i}\t{a}\t{b}\t{c}" for i, (_, (a, b, c), _) in enumerate(faces)]
    out += ["\t\t}", "\t}", "\t*MATERIAL_REF 0", "}"]
    return ("\r\n".join(out) + "\r\n").encode("ascii")


def skin():
    """Dark anodised metal: a fine grain along the rail, light worn edges, dark pockets in the sides."""
    from PIL import Image, ImageDraw, ImageFilter

    rnd = random.Random(1945)
    n = SIZE
    base = Image.new("L", (n, n))
    base.putdata([rnd.randrange(256) for _ in range(n * n)])
    # Both must meet themselves at the picture's left and right edge, where it repeats.
    wide = Image.new("L", (3 * n, n))
    for i in range(3):
        wide.paste(base, (i * n, 0))
    grain = wide.filter(ImageFilter.BoxBlur((5, 0))).crop((n, 0, 2 * n, n))
    spots = wide.filter(ImageFilter.GaussianBlur(7)).crop((n, 0, 2 * n, n))
    tone = [0.0] * (n * n)
    g, f, s = grain.tobytes(), base.tobytes(), spots.tobytes()
    for i in range(n * n):
        tone[i] = 1 + (g[i] - 128) / 128 * 0.30 + (f[i] - 128) / 128 * 0.05 + (s[i] - 128) / 128 * 1.2
    # Light and dark over it.
    light = Image.new("L", (n, n), 128)
    d = ImageDraw.Draw(light)
    a, b = ROWS["side"]
    # The side's long face runs from 0.30 to 0.94 of its row: six pockets with a lit lower lip.
    y0, y1 = a + 1.5 + 0.44 * 61, a + 1.5 + 0.80 * 61
    for i in range(3):
        x0 = i * n / 3 + 12
        x1 = x0 + n / 3 - 24
        d.rounded_rectangle([x0 - 1, y0 - 1, x1 + 1, y1 + 2], radius=11, fill=176)
        d.rounded_rectangle([x0, y0 - 1, x1, y1], radius=10, fill=52)
        d.rounded_rectangle([x0 + 2, y0 + 5, x1 - 2, y1], radius=9, fill=74)
    d.line([0, a + 1.5 + 0.30 * 61, n, a + 1.5 + 0.30 * 61], fill=88, width=3)
    d.line([0, a + 1.5 + 0.95 * 61, n, a + 1.5 + 0.95 * 61], fill=178, width=2)
    d.line([0, a + 2, n, a + 2], fill=170, width=2)
    a, b = ROWS["top"]
    for v, c in ((0.10, 190), (0.52, 190)):
        d.line([0, a + 1.5 + v * 61, n, a + 1.5 + v * 61], fill=c, width=2)
    d.rectangle([0, a + 1.5 + 0.70 * 61, n, b - 1], fill=30)
    for i in range(6):
        # A tooth: worn at both ends, a little darker to the rear. Beside it the slot's floor, lighter in its middle.
        x0 = i * n / 6
        x1 = x0 + (PITCH - SLOT) / PITCH * n / 6
        d.rectangle([x0, a + 9, x0 + 7, a + 32], fill=116)
        d.line([x0 + 0.5, a + 3, x0 + 0.5, a + 38], fill=215, width=3)
        d.line([x1 - 1, a + 3, x1 - 1, a + 38], fill=215, width=3)
        d.rectangle([x1 + 7, a + 1.5 + 0.74 * 61, x0 + n / 6 - 7, b - 3], fill=44)
    a, b = ROWS["bolt"]
    c = (a + b) / 2
    d.ellipse([32 - 29, c - 29, 32 + 29, c + 29], fill=150)
    d.ellipse([32 - 21, c - 21, 32 + 21, c + 21], fill=118)
    d.regular_polygon((32, c, 11), 6, fill=34)
    light = light.filter(ImageFilter.GaussianBlur(0.7))
    # Wear along the lit edges.
    lit = light.tobytes()
    out = []
    for i in range(n * n):
        v = tone[i] * lit[i] / 128
        if lit[i] > 150 and s[i] > 131:
            v *= 1.25
        out.append(max(0, min(255, round(GREY * v))))
    im = Image.new("L", (n, n))
    im.putdata(out)
    return im


# A little darker than the sights' own arms, as the optic's foot beside it.
GREY = 43


def packed(im):
    """DXT5 for a grey picture without holes. Its ends are true greys: a common encoder rounds red, green and blue each its own
    way, which shows as green and blue spots on metal as dark as this."""
    w, h = im.size
    p, out = im.tobytes(), bytearray()
    for y in range(0, h, 4):
        for x in range(0, w, 4):
            block = [p[(y + j) * w + x + i] for j in range(4) for i in range(4)]
            low = min(min(block) * 31 // 255, 30)
            high = max(-(-max(block) * 31 // 255), low + 1)
            a, b = high * 255 / 31, low * 255 / 31
            steps = [a, b, (2 * a + b) / 3, (a + 2 * b) / 3]
            bits = sum(min(range(4), key=lambda s: abs(steps[s] - v)) << 2 * i for i, v in enumerate(block))
            grey = [g << 11 | (g * 63 + 15) // 31 << 5 | g for g in (high, low)]
            out += struct.pack("<Q2HI", 0xFFFF, *grey, bits)
    return bytes(out)


def dds(im):
    """The picture as DXT5 with all its smaller copies. The compiler takes the data as it is and calls it DXT5
    whatever the header says."""
    from PIL import Image

    n, data, levels = im.size[0], b"", 0
    while True:
        data += packed(im.resize((max(4, im.size[0]),) * 2))
        levels += 1
        if im.size[0] == 1:
            break
        im = im.resize((im.size[0] // 2,) * 2, Image.BOX)
    # Caps, height, width, pixel format and size, as the format's header has them.
    head = [124, 0xA1007, n, n, n * n, 0, levels] + [0] * 11 + [32, 4, int.from_bytes(b"DXT5", "little")] + [0] * 5
    return b"DDS " + struct.pack("<31I", *head, 0x401008, 0, 0, 0, 0) + data


def sights(source):
    """The places of each gun's sights in SmartTargetIrons.uc: {gun: (rear, front)}."""
    number = r"(-?[\d.]+)"
    vec = lambda n: rf"{n}=\(X={number},Y={number},Z={number}\)"
    found = {}
    for gun, *v in re.findall(rf'Gun="([^"]+)",{vec("Front")},{vec("Rear")}', source):
        v = [float(x) for x in v]
        found[gun] = (tuple(v[3:]), tuple(v[:3]))
    return found


def main():
    args = [a for a in sys.argv[1:] if a != "--check"]
    root = Path(args[0]) if args else ROOT
    places = sights((root / "Classes/SmartTargetIrons.uc").read_text())
    stale = False
    for name, gun, clamp_at in GUNS:
        mesh = rail(*places[gun], clamp_at)
        data, path = ase(mesh, name), root / "StaticMeshes" / f"{name}.ase"
        if "--check" in sys.argv:
            if not path.is_file() or path.read_bytes() != data:
                print(f"stale: {path.name}")
                stale = True
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        print(f"{path}: {mesh.triangles()} triangles")
    if "--check" not in sys.argv:
        path = root / "Textures/SideRailSkin.dds"
        path.write_bytes(dds(skin()))
        print(path)
    return 1 if stale else 0


if __name__ == "__main__":
    sys.exit(main())
