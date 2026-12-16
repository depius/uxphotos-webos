"""Rasterize the pinned Natural Earth 110m land GeoJSON for the native offline map."""
import json
import math
import sys
from pathlib import Path

from PIL import Image, ImageDraw


size = 1536
world = Image.new("RGB", (size, size), "#152632")
paint = ImageDraw.Draw(world)


def project(point):
    lon, lat = point[:2]
    lat = math.radians(max(-85.05112878, min(85.05112878, lat)))
    return (lon + 180) * size / 360, (1 - math.asinh(math.tan(lat)) / math.pi) * size / 2


for feature in json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))["features"]:
    geometry = feature["geometry"]
    polygons = geometry["coordinates"] if geometry["type"] == "MultiPolygon" else [geometry["coordinates"]]
    for outline, *holes in polygons:
        paint.polygon([project(point) for point in outline], fill="#304e52", outline="#457073")
        for hole in holes:
            paint.polygon([project(point) for point in hole], fill="#152632")

world.save(Path(__file__).resolve().parents[1] / "assets" / "world-natural-earth.png", optimize=True)
