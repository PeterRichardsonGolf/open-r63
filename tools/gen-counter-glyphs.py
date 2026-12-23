#!/usr/bin/env python3
"""Generate the glyphs of the FPS counter: crates/rs3-launch/src/devenv/counter-glyphs.bin.

The font is Noto Sans Regular (SIL Open Font License 1.1; the licence text is next to the output,
NotoSans-LICENSE.txt). Only the characters the counter writes are drawn, once, much larger than
they are shown; the client scales them down to the size of the window.

The file: four bytes (cap height, margin above the capitals and below the baseline, rows, number
of glyphs), then per glyph its character, its width in pixels and its advance in 1/64 pixel (two
bytes, low first), then every glyph's coverage, row by row, 0 to 255.

Usage: python3 tools/gen-counter-glyphs.py NotoSans-Regular.ttf crates/rs3-launch/src/devenv/counter-glyphs.bin
"""

import struct
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

CHARS = " .0123456789FPSms"
EM = 70      # Noto Sans capitals are 0.714 em high: 50 pixels
CAP = 50
MARGIN = 3   # for the round letters, which go a little past the lines


def main(font_file, out):
    font = ImageFont.truetype(font_file, EM, layout_engine=ImageFont.Layout.BASIC)
    rows = CAP + 2 * MARGIN
    head, pixels = b"", b""
    for c in CHARS:
        advance = font.getlength(c)
        ink = font.getbbox(c, anchor="ls")
        width = 0 if c == " " else ink[2]
        if width:
            assert ink[0] >= 0 and ink[1] >= -(CAP + MARGIN) and ink[3] <= MARGIN, (c, ink)
            img = Image.new("L", (width, rows))
            ImageDraw.Draw(img).text((0, MARGIN + CAP), c, font=font, fill=255, anchor="ls")
            width = img.getbbox()[2]
            pixels += img.crop((0, 0, width, rows)).tobytes()
        head += struct.pack("<BBH", ord(c), width, round(advance * 64))
    Path(out).write_bytes(struct.pack("<4B", CAP, MARGIN, rows, len(CHARS)) + head + pixels)


if __name__ == "__main__":
    main(*sys.argv[1:3])
