#!/usr/bin/env python3
"""Rasterize the pinned Lucide strokes into a white SDL tint atlas."""
import runpy
from pathlib import Path
from xml.etree import ElementTree as ET

from PIL import Image, ImageDraw, ImageOps

ROOT = Path(__file__).resolve().parents[1]
SOURCES = ROOT / "assets/brand/sidebar"
PathDrawer = runpy.run_path(str(ROOT / "scripts/generate-donation-brand.py"))["PathDrawer"]
ICONS = (
    "house calendar-days images users-round folder heart clapperboard play settings "
    "folder-open share-2 map history map-pinned info circle-user-round log-out "
    "gallery-horizontal monitor-play skip-back skip-forward pause rotate-cw maximize"
).split()

UNIT = 8
CELL = 48
SIZE = 24 * UNIT
STROKE = 2 * UNIT


def raster(name):
    svg = ET.parse(SOURCES / f"{name}.svg").getroot()
    mask = Image.new("L", (SIZE, SIZE))
    draw = ImageDraw.Draw(mask)

    def line(points):
        draw.line(points, fill=255, width=STROKE, joint="curve")
        for x, y in (points[0], points[-1]):
            r = (STROKE - 1) / 2
            draw.ellipse((x - r, y - r, x + r, y + r), fill=255)

    for element in svg:
        shape = element.tag.rsplit("}", 1)[-1]
        a = element.attrib

        def coords(*keys):
            return [float(a.get(k, 0)) * UNIT for k in keys]

        if shape == "path":
            path = PathDrawer(a["d"], lambda x, y: (x * UNIT, y * UNIT))
            for points in path.contours:
                line(points)
        elif shape in ("polyline", "polygon"):
            values = [float(v) * UNIT for v in a["points"].replace(",", " ").split()]
            points = list(zip(values[::2], values[1::2]))
            line(points + points[:1] if shape == "polygon" else points)
        elif shape == "line":
            x1, y1, x2, y2 = coords("x1", "y1", "x2", "y2")
            line([(x1, y1), (x2, y2)])
        elif shape in ("circle", "ellipse"):
            x, y = coords("cx", "cy")
            rx, ry = coords("r", "r") if shape == "circle" else coords("rx", "ry")
            draw.ellipse((x-rx-UNIT, y-ry-UNIT, x+rx+UNIT, y+ry+UNIT),
                         outline=255, width=STROKE)
        elif shape == "rect":
            x, y, w, h, r = coords("x", "y", "width", "height", "rx")
            draw.rounded_rectangle((x-UNIT, y-UNIT, x+w+UNIT, y+h+UNIT),
                                   radius=r+UNIT, outline=255, width=STROKE)
        else:
            raise ValueError(f"{name}: unsupported SVG shape {shape}")
    return mask.resize((CELL, CELL), Image.Resampling.LANCZOS)


alpha = Image.new("L", (CELL * (len(ICONS) + 1), CELL))
for i, icon in enumerate(ICONS):
    alpha.paste(raster(icon), (i * CELL, 0))
alpha.paste(ImageOps.mirror(raster("rotate-cw")), (len(ICONS) * CELL, 0))
atlas = Image.new("RGBA", alpha.size, (255, 255, 255, 255))
atlas.putalpha(alpha)
atlas.save(SOURCES.parent / "sidebar-icons.png", optimize=True)
