#!/usr/bin/env python3
"""Generate the breaching shotgun's gear-room picture for SmartTarget (KitBreachGun.dds).

Our own art, drawn from numbers: a short pump shotgun seen from the side (stock, grip, receiver, pump, barrel and
magazine tube), dark grey with a lighter top edge, on a transparent 64 x 64 texture. The gear room's item box draws
a 64 x 56 region unscaled (R6MenuGearGadget's button is 66 x 58), so the gun sits in rows 4 to 59.

It replaces a reference to the stock M1 picture (R6TextureMenuEquipment.Weapons_01): the SDK compiler asserts in
UTexture::Serialize on that 1.60 package, depending on what else the package compiles (an uninitialised flag), so a
package default that names it does not build reliably. A placeholder until the final picture is chosen.

Usage: python3 tools/gen-kit-art.py mods-src/smart-target/Textures
"""

import sys
from pathlib import Path

from PIL import Image, ImageDraw

SCALE = 4  # drawn at 4x and reduced, for smooth edges
SIZE = 64

BODY = (58, 60, 62, 255)
EDGE = (120, 124, 128, 255)
WOOD = (74, 66, 58, 255)


def poly(d, pts, fill):
    d.polygon([(x * SCALE, y * SCALE) for x, y in pts], fill=fill)


def rect(d, x0, y0, x1, y1, fill):
    d.rectangle([x0 * SCALE, y0 * SCALE, x1 * SCALE - 1, y1 * SCALE - 1], fill=fill)


def gun():
    img = Image.new("RGBA", (SIZE * SCALE, SIZE * SCALE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # Stock (left), falling to the butt.
    poly(d, [(3, 30), (20, 27), (22, 32), (8, 40), (3, 40)], BODY)
    # Pistol grip.
    poly(d, [(20, 30), (25, 31), (23, 41), (18, 41)], BODY)
    # Receiver.
    rect(d, 20, 26, 34, 33, BODY)
    rect(d, 21, 26, 34, 27, EDGE)
    # Trigger guard.
    poly(d, [(24, 33), (29, 33), (28, 36), (25, 36)], (0, 0, 0, 0))
    d.arc([24 * SCALE, 31 * SCALE, 30 * SCALE, 37 * SCALE], 0, 180, fill=BODY, width=SCALE)
    # Barrel and the magazine tube under it.
    rect(d, 34, 27, 61, 29, BODY)
    rect(d, 34, 27, 61, 28, EDGE)
    rect(d, 34, 30, 56, 32, BODY)
    # Pump.
    rect(d, 38, 29, 50, 34, WOOD)
    rect(d, 38, 29, 50, 30, EDGE)
    # Front sight.
    rect(d, 59, 26, 61, 27, BODY)
    return img.resize((SIZE, SIZE), Image.LANCZOS)


def main():
    out = Path(sys.argv[1] if len(sys.argv) > 1 else "mods-src/smart-target/Textures")
    out.mkdir(parents=True, exist_ok=True)
    p = out / "KitBreachGun.dds"
    gun().save(p, pixel_format="DXT5")
    print(p)


if __name__ == "__main__":
    main()
