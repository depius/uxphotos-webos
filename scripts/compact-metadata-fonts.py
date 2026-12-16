#!/usr/bin/env python3
"""Subset the full OFL Noto Sans SC font for Chinese and Japanese metadata."""
import argparse
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont


def decode_pairs(codec, lead, trails):
    letters = set()
    for high in lead:
        for low in trails:
            try:
                letters.update(map(ord, bytes((high, low)).decode(codec)))
            except UnicodeDecodeError:
                pass
    return letters


def compact(source, output, wanted):
    with TTFont(source) as font:
        covered = set(font.getBestCmap()) & wanted
        opts = subset.Options()
        opts.layout_features = []
        opts.name_IDs = [0, 1, 2, 4, 6, 13, 14]
        sub = subset.Subsetter(opts)
        sub.populate(unicodes=covered)
        sub.subset(font)
        font.save(output)
    return covered


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("full", type=Path, help="directory with the original UxPhotos Han TTFs")
    parser.add_argument("--out", type=Path, default=Path("assets/fonts"))
    args = parser.parse_args()
    names = decode_pairs("gb2312", range(0xb0, 0xd8), range(0xa1, 0xff))
    names |= decode_pairs("euc_jp", range(0xb0, 0xd0), range(0xa1, 0xff))
    names |= set(range(0x3000, 0x3100)) | set(range(0xff00, 0xffe0))
    # Keep characters found in the prior Chinese and Japanese user-facing catalogs
    # when reproducing from the full-size 1.0.14 source.
    catalog = args.full.parent / "locales" / "messages.json"
    if catalog.is_file():
        import json
        for row in json.loads(catalog.read_text(encoding="utf-8")).values():
            names.update(ord(c) for locale in ("zh-CN", "ja") for c in row.get(locale, "") if ord(c) > 0x3000)
    name = "UxPhotos-Han-SC.ttf"
    compact(args.full / name, args.out / name, names)


if __name__ == "__main__":
    main()
