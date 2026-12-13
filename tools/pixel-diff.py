#!/usr/bin/env python3
"""Compares two screenshots pixel by pixel.

Usage: pixel-diff.py A.png B.png [--threshold N] [--block N] [--out DIFF.png]
       pixel-diff.py --self-test

Prints the size, the pixels that differ at all, those that differ by more than N in any channel
(default 8, above dither), the largest channel difference, and the bounding box of the pixels
over the threshold. `--out` writes a diff image (the amplified absolute difference).
`--block N` first averages each image over N x N blocks: the renderer's per-frame dither (two
frames of one still scene differ in nearly every pixel by up to about 10) averages out, and a real
change (a moved or missing shadow) does not.
Exit code 0 when the images have the same size; 1 otherwise. Needs numpy and Pillow.
"""
import sys

import numpy as np
from PIL import Image


def diff(a, b, threshold):
    """(pixels, differing, over, max_diff, bbox) for two H x W x C uint8 arrays."""
    if a.shape != b.shape:
        raise ValueError(f"sizes differ: {a.shape} against {b.shape}")
    d = np.abs(a.astype(np.int16) - b.astype(np.int16)).max(axis=2)
    over = d > threshold
    ys, xs = np.nonzero(over)
    bbox = (int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max())) if len(xs) else None
    return d.size, int((d > 0).sum()), int(over.sum()), int(d.max()), bbox, d


def blocks(a, n):
    """`a` averaged over n x n blocks (the edges that do not fill a block are dropped)."""
    h, w = a.shape[0] // n * n, a.shape[1] // n * n
    return a[:h, :w].astype(np.float32).reshape(h // n, n, w // n, n, -1).mean(axis=(1, 3)).round().astype(np.uint8)


def self_test():
    rng = np.random.default_rng(1)
    base = rng.integers(60, 180, (64, 96, 1)).repeat(3, axis=2).astype(np.int16)
    a = np.clip(base + rng.integers(-10, 11, base.shape), 0, 255).astype(np.uint8)
    b = np.clip(base + rng.integers(-10, 11, base.shape), 0, 255).astype(np.uint8)
    assert diff(a, b, 8)[2] > 1000, "dither alone differs per pixel"
    assert diff(blocks(a, 16), blocks(b, 16), 8)[3] <= 4, "and averages out over blocks"
    c = a.copy()
    c[16:32, 32:48] = 0  # a shadow-sized change
    assert diff(blocks(a, 16), blocks(c, 16), 8)[2] == 1
    a = np.zeros((10, 20, 3), np.uint8)
    b = a.copy()
    assert diff(a, b, 8)[:5] == (200, 0, 0, 0, None)
    b[2, 3] = (1, 0, 0)
    b[5, 7] = (0, 40, 0)
    b[6, 9] = (0, 0, 9)
    n, any_, over, mx, bbox, _ = diff(a, b, 8)
    assert (n, any_, over, mx, bbox) == (200, 3, 2, 40, (7, 5, 9, 6)), (n, any_, over, mx, bbox)
    try:
        diff(a, np.zeros((10, 21, 3), np.uint8), 8)
        raise SystemExit("different sizes must fail")
    except ValueError:
        pass
    print("self-test ok")


def main():
    args = sys.argv[1:]
    if args[:1] == ["--self-test"]:
        return self_test()
    thr, out, files, block = 8, None, [], 1
    while args:
        x = args.pop(0)
        if x == "--threshold":
            thr = int(args.pop(0))
        elif x == "--block":
            block = int(args.pop(0))
        elif x == "--out":
            out = args.pop(0)
        else:
            files.append(x)
    if len(files) != 2:
        sys.exit(__doc__)
    a, b = (np.asarray(Image.open(f).convert("RGB")) for f in files)
    if block > 1:
        a, b = blocks(a, block), blocks(b, block)
    try:
        n, any_, over, mx, bbox, d = diff(a, b, thr)
    except ValueError as e:
        print(e)
        return 1
    unit = f" blocks of {block}x{block}" if block > 1 else ""
    print(f"{a.shape[1]}x{a.shape[0]}{unit}: {any_} pixels differ ({100 * any_ / n:.3f}%), "
          f"{over} by more than {thr} ({100 * over / n:.3f}%), largest channel difference {mx}, "
          f"box over the threshold {bbox}")
    if out:
        Image.fromarray(np.clip(d * 8, 0, 255).astype(np.uint8)).save(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
