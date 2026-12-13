#!/usr/bin/env python3
"""Generate the shot-out latch hole decal for SmartTarget (DoorHole.dds).

Our own art, drawn from numbers: a ragged hole, black at the centre, a splintered dark rim and a few cracks running
out, on a white texture (the decal modulates the leaf 1x: white leaves it as it is, darker darkens it). Drawn at 64 x 64, saved at 256 x 256. The door zone rule projects it onto both faces of a leaf whose latch a shell
destroyed (SmartTargetDoorHole, a projector attached to the leaf so it swings with it). Design: a decal now, a holed mesh later.

Usage: python3 tools/gen-door-hole-art.py mods-src/smart-target/Textures
"""

import math
import random
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

SIZE = 64
SCALE = 4


# Drawn for the 1x modulate blend (SmartTargetDoorHole, PB_Modulate1X): white leaves the leaf as it is, darker darkens
# it (the rim and cracks are dark brown, the hole black).
NEUTRAL = (255, 255, 255, 255)


def hole():
    rnd = random.Random(1205)
    n = SIZE * SCALE
    c = n / 2
    img = Image.new("RGBA", (n, n), NEUTRAL)
    d = ImageDraw.Draw(img)
    # Cracks: thin dark lines out from the centre.
    for _ in range(9):
        a = rnd.uniform(0, 2 * math.pi)
        r = rnd.uniform(0.30, 0.47) * n
        d.line([(c, c), (c + r * math.cos(a), c + r * math.sin(a))], fill=(70, 62, 56, 255), width=SCALE)
    # Splintered rim: a jagged ring, dark brown.
    rim = []
    for i in range(40):
        a = 2 * math.pi * i / 40
        r = (0.28 + rnd.uniform(-0.05, 0.07)) * n
        rim.append((c + r * math.cos(a), c + r * math.sin(a)))
    d.polygon(rim, fill=(50, 40, 32, 255))
    # The hole: jagged, black.
    core = []
    for i in range(32):
        a = 2 * math.pi * i / 32
        r = (0.19 + rnd.uniform(-0.04, 0.04)) * n
        core.append((c + r * math.cos(a), c + r * math.sin(a)))
    d.polygon(core, fill=(2, 2, 2, 255))
    img = img.filter(ImageFilter.GaussianBlur(SCALE * 0.6))
    return img.resize((SIZE, SIZE), Image.LANCZOS)


def main():
    out = Path(sys.argv[1] if len(sys.argv) > 1 else "mods-src/smart-target/Textures")
    out.mkdir(parents=True, exist_ok=True)
    # A 256 x 256 DXT5 DDS, one level (the importer's MIPS=Off), like the wheel's art. Not a TGA, and not smaller: the
    # UCC importer's TGA path and its DDS of 64 x 64 give a texture with no data (TEXF_NODATA, which D3DDrv maps to
    # D3DFMT_UNKNOWN: a zero-filled texture, the user's black box). 256 x 256 imports as DXT5.
    p = out / "DoorHole.dds"
    # The projector's axis meets the texture's TOP edge, at u 0.5 (fix pass 4, measured with a texture that encodes u and
    # v in its colours), and v grows downward: the hole is small (rim 18 px in radius, 9 uu at DrawScale 0.5) and
    # centred at (0.5, 0.08), so the whole rim is inside the texture and the hole sits about 10 uu under the aimed
    # point. The projection repeats the texture vertically, a span (128 uu) apart: farther than a leaf is tall.
    canvas = Image.new("RGBA", (256, 256), NEUTRAL)
    art = hole().convert("RGBA").resize((51, 51), Image.LANCZOS)
    canvas.paste(art, (128 - 25, 20 - 25))
    canvas.save(p, pixel_format="DXT5")
    print(p)


if __name__ == "__main__":
    main()
