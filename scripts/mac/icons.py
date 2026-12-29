"""Draws the icons of the macOS app from the shapes in assets/logo.

    python scripts/mac/icons.py

Needs Pillow. The results are in the repository, so it only has to run after the logo
has changed.
"""

import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw

ASSETS = Path(__file__).resolve().parents[2] / "assets"
SHARP = 4  # Drawn so much larger first, for smooth edges.

BLACK, WHITE = (18, 18, 18, 255), (220, 220, 220, 255)
# The square of an icon on macOS: 824 of 1024, with this corner.
SQUARE, CORNER = 824 / 1024, 185 / 1024
# The two strokes of the logo in its own 256 units: their middle line, its corner and
# how wide they are. As in tandem-mark.svg.
TOP, LOW, BENT, WIDE = 54, 202, 24, 40


def mark(draw, left, top, unit, color):
    """Both strokes. `unit` is how large one of the 256 is."""
    half = WIDE / 2

    def at(x, y):
        return left + x * unit, top + y * unit

    def box(x0, y0, x1, y1):
        draw.rectangle([*at(x0, y0), *at(x1, y1)], fill=color)

    def dot(x, y):
        draw.ellipse([*at(x - half, y - half), *at(x + half, y + half)], fill=color)

    for outer, bend, side in ((46, 74, 1), (210, 182, -1)):
        stem = bend + side * BENT
        dot(outer, TOP)
        box(min(outer, bend), TOP - half, max(outer, bend), TOP + half)
        middle = at(bend, TOP + BENT)
        radius = (BENT + half) * unit
        area = [middle[0] - radius, middle[1] - radius, middle[0] + radius, middle[1] + radius]
        angles = (270, 360) if side > 0 else (180, 270)
        draw.arc(area, *angles, fill=color, width=round(WIDE * unit))
        box(stem - half, TOP + BENT, stem + half, LOW)
        dot(stem, LOW)


def app_icon(size):
    large = size * SHARP
    image = Image.new("RGBA", (large, large))
    draw = ImageDraw.Draw(image)
    square = large * SQUARE
    edge = (large - square) / 2
    draw.rounded_rectangle([edge, edge, large - edge, large - edge], large * CORNER, fill=BLACK)
    # As large in its square as in tandem-icon.svg.
    unit = square * 0.68 / 256
    start = edge + square * 0.16
    mark(draw, start, start, unit, WHITE)
    return image.resize((size, size), Image.Resampling.LANCZOS)


def menu_bar_icon(size):
    large = size * SHARP
    image = Image.new("RGBA", (large, large))
    mark(ImageDraw.Draw(image), 0, 0, large / 256, (0, 0, 0, 255))
    return image.resize((size, size), Image.Resampling.LANCZOS)


def png(image):
    data = io.BytesIO()
    image.save(data, "PNG", optimize=True)
    return data.getvalue()


def icns():
    kinds = {
        b"icp4": 16, b"icp5": 32, b"ic07": 128, b"ic08": 256, b"ic09": 512,
        b"ic11": 32, b"ic12": 64, b"ic13": 256, b"ic14": 512, b"ic10": 1024,
    }  # fmt: skip
    drawn = {size: png(app_icon(size)) for size in set(kinds.values())}
    parts = b"".join(
        kind + struct.pack(">I", 8 + len(drawn[size])) + drawn[size]
        for kind, size in kinds.items()
    )
    return b"icns" + struct.pack(">I", 8 + len(parts)) + parts


if __name__ == "__main__":
    folder = ASSETS / "mac"
    folder.mkdir(exist_ok=True)
    (folder / "menu-bar.png").write_bytes(png(menu_bar_icon(54)))
    (folder / "tandem.icns").write_bytes(icns())
