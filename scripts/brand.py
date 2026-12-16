#!/usr/bin/env python3
"""Generate original launcher and splash PNGs with Pillow."""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
DEST = ROOT / "packaging/webos"
FONT = ROOT / "assets/fonts/DM-Sans.ttf"
BACKGROUND = "#0a0f14"
ACCENT = "#9ff0cc"


def badge(size):
    scale = size * 4
    canvas = Image.new("RGB", (scale, scale), "#111820")
    draw = ImageDraw.Draw(canvas)
    draw.rounded_rectangle((scale * .115, scale * .115, scale * .885, scale * .885),
                           radius=scale * .22, fill="#233f3e")
    path = [(0.255, 0.64), (0.425, 0.43), (0.53, 0.54), (0.675, 0.35), (0.768, 0.454)]
    ink = [(round(scale * x), round(scale * y)) for x, y in path]
    thickness = max(4, round(scale * .046))
    draw.line(ink, fill=ACCENT, width=thickness, joint="curve")
    for x, y in (ink[0], ink[-1]):
        r = thickness / 2
        draw.ellipse((x-r, y-r, x+r, y+r), fill=ACCENT)
    draw.ellipse((scale * .266, scale * .322, scale * .325, scale * .381), fill="#6eb8b6")
    return canvas.resize((size, size), Image.Resampling.LANCZOS)


def main():
    badge(80).save(DEST / "icon.png", optimize=True)
    badge(130).save(DEST / "largeIcon.png", optimize=True)
    splash = Image.new("RGB", (1920, 1080), BACKGROUND)
    splash.paste(badge(94), (913, 408))
    draw = ImageDraw.Draw(splash)
    draw.text((960, 566), "UxPhotos", fill="#f1f5f1",
             font=ImageFont.truetype(FONT, 64), anchor="mm")
    splash.save(DEST / "splash.png", optimize=True)


if __name__ == "__main__":
    main()
