#!/usr/bin/env python3
"""Draws the app's icon: crates/window/ui/icon.png, icon.ico and icon.icns. Needs Pillow. Run it after a change here."""
from pathlib import Path

from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent.parent / "crates/window/ui"
SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
# Drawn at four times the size, on a field of 24 by 24 like the drawings in the window.
BIG = 1024


def curve(a, b, c, d):
    for i in range(33):
        t = i / 32
        yield tuple(((1 - t) ** 3 * a[k] + 3 * (1 - t) ** 2 * t * b[k] + 3 * (1 - t) * t * t * c[k] + t ** 3 * d[k])
                    * BIG / 24 for k in (0, 1))


image = Image.new("RGBA", (BIG, BIG))
draw = ImageDraw.Draw(image)
draw.rounded_rectangle((0, 0, BIG - 1, BIG - 1), BIG * 0.21, "#2c7044")
shield = [(p[0] * BIG / 24, p[1] * BIG / 24) for p in [(12, 3.6), (19.2, 6.4)]]
shield += curve((19.2, 11.8), (19.2, 16), (16.2, 19), (12, 20.4))
shield += curve((12, 20.4), (7.8, 19), (4.8, 16), (4.8, 11.8))
shield += [(4.8 * BIG / 24, 6.4 * BIG / 24)]
draw.polygon(shield, "white")
check = [(x * BIG / 24, y * BIG / 24) for x, y in [(8.3, 12.1), (11, 14.8), (15.8, 9.3)]]
wide = BIG * 2 // 24
draw.line(check, "#2c7044", wide, joint="curve")
for x, y in (check[0], check[-1]):
    draw.ellipse((x - wide / 2, y - wide / 2, x + wide / 2, y + wide / 2), "#2c7044")

image.resize((256, 256), Image.LANCZOS).save(OUT / "icon.png", optimize=True)
image.save(OUT / "icon.ico", sizes=[(s, s) for s in SIZES])
# Icons on a Mac have empty space around them.
mac = Image.new("RGBA", (BIG, BIG))
mac.paste(image.resize((824, 824), Image.LANCZOS), (100, 100))
mac.save(OUT / "icon.icns")
