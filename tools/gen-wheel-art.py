#!/usr/bin/env python3
"""Generate the 8-way command wheel's textures for SmartTarget.

All art is our own, drawn from the wheel's draft visual numbers. Everything is white with alpha: the wheel tints it with the team colour at draw time, as the
stock rose tints its own art.

Segments come in three shapes, and the other five directions are drawn by flipping them in the
canvas (a negative UL or VL in DrawTile):
- WheelSegUp: sector 0, centred straight up. Flip V for sector 4.
- WheelSegRight: sector 2. Flip H for sector 6.
- WheelSegDiag: sector 1. Flip V for 3, H and V for 5, H for 7.

Each shape comes plain and focused (the focused outer radius grows by 18). Darts take the same three
shapes. Each 256x256 texture puts the wheel's centre at a fixed pixel (CENTRES below); the wheel
class uses the same numbers.

Alpha carries the look:
- a plain segment fills at 24% with a 70% edge;
- a focused one fills at 92% with a full edge.

Usage: python3 tools/gen-wheel-art.py mods-src/smart-target/Textures
"""

import math
import sys
from pathlib import Path

from PIL import Image, ImageDraw

SS = 4          # supersampling factor
SIZE = 256      # texture size (power of two)
R_IN, R_OUT, GROW, GAP = 92.0, 196.0, 18.0, 6.0
EDGE_PLAIN, EDGE_FOCUS = 1.25, 2.5
FILL_PLAIN, FILL_FOCUS = 0.24, 0.92
LINE_PLAIN, LINE_FOCUS = 0.70, 1.00

# Wheel centre in each texture, in texture pixels (x, y). SmartTargetCmdWheel uses the same values.
CENTRES = {"Up": (128, 230), "Right": (26, 128), "Diag": (26, 230)}
SECTOR = {"Up": 0, "Right": 2, "Diag": 1}


def pt(cx, cy, r, deg):
    a = math.radians(deg)
    return (cx + r * math.sin(a), cy - r * math.cos(a))


def segment_poly(cx, cy, sector, r_in, r_out, steps=48):
    """The parallel-gap ring segment as a polygon, in supersampled pixels."""
    mid, h = sector * 45.0, 22.5
    d_out = math.degrees(math.asin((GAP / 2) / r_out))
    d_in = math.degrees(math.asin((GAP / 2) / r_in))
    a0o, a1o = mid - h + d_out, mid + h - d_out
    a0i, a1i = mid - h + d_in, mid + h - d_in
    pts = [pt(cx, cy, r_out, a0o + (a1o - a0o) * t / steps) for t in range(steps + 1)]
    pts += [pt(cx, cy, r_in, a1i - (a1i - a0i) * t / steps) for t in range(steps + 1)]
    return pts


def segment(shape, focused):
    cx, cy = CENTRES[shape]
    s = SS
    img = Image.new("L", (SIZE * s, SIZE * s), 0)
    d = ImageDraw.Draw(img)
    r_out = (R_OUT + (GROW if focused else 0.0)) * s
    poly = segment_poly(cx * s, cy * s, SECTOR[shape], R_IN * s, r_out)
    fill = FILL_FOCUS if focused else FILL_PLAIN
    line = LINE_FOCUS if focused else LINE_PLAIN
    width = (EDGE_FOCUS if focused else EDGE_PLAIN) * s
    d.polygon(poly, fill=int(255 * fill))
    d.line(poly + [poly[0]], fill=int(255 * line), width=max(1, round(width)), joint="curve")
    return to_rgba(img.resize((SIZE, SIZE), Image.LANCZOS))


def dart(shape):
    cx, cy = CENTRES[shape]
    s = SS
    img = Image.new("L", (SIZE * s, SIZE * s), 0)
    d = ImageDraw.Draw(img)
    a = SECTOR[shape] * 45.0
    tip = pt(cx * s, cy * s, 80 * s, a)
    left = pt(cx * s, cy * s, 60 * s, a - 9)
    right = pt(cx * s, cy * s, 60 * s, a + 9)
    d.polygon([tip, left, right], fill=int(255 * 0.95))
    return to_rgba(img.resize((SIZE, SIZE), Image.LANCZOS))


def disc(radius_frac, alpha, ring=None):
    """A soft-edged disc (or ring of the given width) centred in a SIZE texture, for scaling up."""
    s = SS
    img = Image.new("L", (SIZE * s, SIZE * s), 0)
    d = ImageDraw.Draw(img)
    c = SIZE * s / 2
    r = radius_frac * SIZE * s / 2
    if ring is None:
        d.ellipse([c - r, c - r, c + r, c + r], fill=int(255 * alpha))
    else:
        d.ellipse([c - r, c - r, c + r, c + r], outline=int(255 * alpha), width=max(1, round(ring * s)))
    return to_rgba(img.resize((SIZE, SIZE), Image.LANCZOS))


def to_rgba(alpha):
    out = Image.new("RGBA", alpha.size, (255, 255, 255, 0))
    out.putalpha(alpha)
    return out


def main():
    out = Path(sys.argv[1] if len(sys.argv) > 1 else "mods-src/smart-target/Textures")
    out.mkdir(parents=True, exist_ok=True)
    for shape in CENTRES:
        segment(shape, False).save(out / f"WheelSeg{shape}.dds", pixel_format="DXT5")
        segment(shape, True).save(out / f"WheelSeg{shape}F.dds", pixel_format="DXT5")
        dart(shape).save(out / f"WheelDart{shape}.dds", pixel_format="DXT5")
    # Glass disc and hub: drawn at the texture's full width and scaled to their radius.
    disc(0.98, 1.0).save(out / "WheelDisc.dds", pixel_format="DXT5")
    disc(0.94, 1.0, ring=3.0).save(out / "WheelRing.dds", pixel_format="DXT5")
    for f in sorted(out.glob("Wheel*.dds")):
        print(f)


if __name__ == "__main__":
    main()
