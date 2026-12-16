#!/usr/bin/env python3
"""Build the bundled static fallbacks from Google Fonts source TTF files."""
import argparse
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

HAN = "U+2000-206F,U+3000-303F,U+3040-30FF,U+31F0-31FF,U+3400-9FFF,U+F900-FAFF,U+FF00-FFEF"
ALPHABET = "U+0020-024F,U+0300-052F,U+1C80-1C8F,U+2000-206F,U+20A0-20CF"


def build(source, destination, name, coverage):
    font = TTFont(source)
    if "fvar" in font:
        coordinates = {axis.axisTag: axis.defaultValue for axis in font["fvar"].axes}
        coordinates["wght"] = 400
        instantiateVariableFont(font, coordinates, inplace=True)
    options = subset.Options()
    options.name_IDs = [0, 1, 2, 4, 6, 13, 14]
    selection = subset.Subsetter(options)
    selection.populate(unicodes=subset.parse_unicodes(coverage))
    selection.subset(font)
    for record in font["name"].names:
        if record.nameID in {1, 4, 6}:
            record.string = (name.replace(" ", "") if record.nameID == 6 else name)
    font.save(destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sources", type=Path, help="directory with the three Noto TTFs and license files")
    parser.add_argument("--output", type=Path, default=Path("assets/fonts"))
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    for prefix, filename, name, coverage in [
        ("notosans", "UxPhotos-Alphabet", "UxPhotos Alphabet", ALPHABET),
        ("notosanssc", "UxPhotos-Han-SC", "UxPhotos Han SC", HAN),
        ("notosansjp", "UxPhotos-Han-JP", "UxPhotos Han JP", HAN),
    ]:
        source = next(args.sources.glob(f"{prefix}-NotoSans*.ttf"))
        build(source, args.output / f"{filename}.ttf", name, coverage)
        notice = (args.sources / f"{prefix}-OFL.txt").read_text(encoding="utf-8")
        (args.output / f"{filename}-OFL.txt").write_text(
            "\n".join(line.rstrip() for line in notice.splitlines()) + "\n", encoding="utf-8")
        print((args.output / f"{filename}.ttf").stat().st_size, filename)


if __name__ == "__main__":
    main()
