#!/usr/bin/env python3
"""Draw the Flaude app icon: a pixel-art mascot that is a fork (Flaude = fork + Claude) on a
dark rounded square, the colour of the app's own terminal.

Usage: make-icon.py <output .iconset directory>
       make-icon.py --preview <file.png>      (one 1024 px render, for looking at the design)

Renders every size iconutil expects straight from vector drawing (no scaling artefacts).
Requires a python3 with Quartz (pyobjc); `make icon` explains what is missing.
"""
import os
import sys

import Quartz

# name -> pixel size, as iconutil expects them
SIZES = {
    "icon_16x16.png": 16,
    "icon_16x16@2x.png": 32,
    "icon_32x32.png": 32,
    "icon_32x32@2x.png": 64,
    "icon_128x128.png": 128,
    "icon_128x128@2x.png": 256,
    "icon_256x256.png": 256,
    "icon_256x256@2x.png": 512,
    "icon_512x512.png": 512,
    "icon_512x512@2x.png": 1024,
}

# The mascot, row by row from the top. `#` is body, `E` an eye, `S` the smile, `B` a blush
# cheek, `.` nothing. Four tines up as
# hair, the wide head is the face, the handle is the body, two feet at the bottom. It is a
# picture: change the characters to change the mascot.
MASCOT = [
    "..##.##.##.##..",
    "..##.##.##.##..",
    "..##.##.##.##..",
    "..##.##.##.##..",
    "..###########..",
    "..###E###E###..",
    "..###E###E###..",
    "..#B#######B#..",
    "..###S###S###..",
    "...###SSS###...",
    ".....#####.....",
    "......###......",
    "......###......",
    "......###......",
    ".....##.##.....",
]

BACKGROUND_TOP = (0.165, 0.158, 0.243, 1.0)     # deep indigo
BACKGROUND_BOTTOM = (0.086, 0.086, 0.141, 1.0)  # near black
BODY = (0.886, 0.533, 0.376, 1.0)               # warm coral
BODY_LIGHT = (0.965, 0.690, 0.545, 1.0)         # left edge catches the light
BODY_DARK = (0.722, 0.384, 0.267, 1.0)          # right edge in shade
EYE = (0.098, 0.090, 0.129, 1.0)
BLUSH = (0.945, 0.447, 0.416, 1.0)             # rosy cheeks
SHADOW = (0.0, 0.0, 0.0, 0.28)

CELL = 42  # points per pixel of the mascot on the 1024 grid


def cell_colour(rows, y, x):
    """Body, light or dark: the leftmost cell of a run catches the light, the rightmost is in
    shade, which gives the flat pixel art a little volume."""
    row = rows[y]
    left = x == 0 or row[x - 1] == "."
    right = x == len(row) - 1 or row[x + 1] == "."
    if row[x] in "ES":
        return EYE
    if row[x] == "B":
        return BLUSH
    if left and not right:
        return BODY_LIGHT
    if right and not left:
        return BODY_DARK
    return BODY


def fill_rect(ctx, colour, x, y, w, h):
    Quartz.CGContextSetRGBFillColor(ctx, *colour)
    Quartz.CGContextFillRect(ctx, Quartz.CGRectMake(x, y, w, h))


def draw_background(ctx):
    # macOS icon grid: the shape fills 824 of 1024 points, centred.
    inset, side, radius = 100, 824, 185
    shape = Quartz.CGPathCreateWithRoundedRect(
        Quartz.CGRectMake(inset, inset, side, side), radius, radius, None
    )
    Quartz.CGContextSaveGState(ctx)
    Quartz.CGContextAddPath(ctx, shape)
    Quartz.CGContextClip(ctx)
    space = Quartz.CGColorSpaceCreateWithName(Quartz.kCGColorSpaceSRGB)
    gradient = Quartz.CGGradientCreateWithColorComponents(
        space, list(BACKGROUND_TOP) + list(BACKGROUND_BOTTOM), [0.0, 1.0], 2
    )
    Quartz.CGContextDrawLinearGradient(
        ctx, gradient, Quartz.CGPointMake(0, inset + side), Quartz.CGPointMake(0, inset), 0
    )
    Quartz.CGContextRestoreGState(ctx)
    # A hairline inside the edge, so the tile reads on a dark Dock too.
    Quartz.CGContextAddPath(ctx, shape)
    Quartz.CGContextSetRGBStrokeColor(ctx, 1.0, 1.0, 1.0, 0.07)
    Quartz.CGContextSetLineWidth(ctx, 3)
    Quartz.CGContextStrokePath(ctx)


def draw_mascot(ctx):
    rows = MASCOT
    height = len(rows) * CELL
    width = len(rows[0]) * CELL
    left = 512 - width / 2
    top = 512 + height / 2 + 6
    # A soft shadow under the feet.
    Quartz.CGContextSetRGBFillColor(ctx, *SHADOW)
    Quartz.CGContextFillEllipseInRect(
        ctx, Quartz.CGRectMake(512 - 120, top - height - 30, 240, 36)
    )
    for y, row in enumerate(rows):
        for x, char in enumerate(row):
            if char == ".":
                continue
            fill_rect(ctx, cell_colour(rows, y, x), left + x * CELL, top - (y + 1) * CELL, CELL, CELL)


def draw(size: int):
    """Return a CGImage of the icon at `size` x `size` pixels (drawn on a 1024 grid)."""
    space = Quartz.CGColorSpaceCreateWithName(Quartz.kCGColorSpaceSRGB)
    ctx = Quartz.CGBitmapContextCreate(
        None, size, size, 8, 0, space, Quartz.kCGImageAlphaPremultipliedLast
    )
    Quartz.CGContextScaleCTM(ctx, size / 1024.0, size / 1024.0)
    Quartz.CGContextSetAllowsAntialiasing(ctx, True)
    Quartz.CGContextSetInterpolationQuality(ctx, Quartz.kCGInterpolationHigh)
    draw_background(ctx)
    draw_mascot(ctx)
    return Quartz.CGBitmapContextCreateImage(ctx)


def write_png(image, path: str):
    url = Quartz.CFURLCreateWithFileSystemPath(None, path, Quartz.kCFURLPOSIXPathStyle, False)
    dest = Quartz.CGImageDestinationCreateWithURL(url, "public.png", 1, None)
    Quartz.CGImageDestinationAddImage(dest, image, None)
    if not Quartz.CGImageDestinationFinalize(dest):
        raise SystemExit(f"could not write {path}")


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "--preview":
        write_png(draw(1024), sys.argv[2])
        return
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for name, size in SIZES.items():
        write_png(draw(size), os.path.join(out, name))


if __name__ == "__main__":
    main()
