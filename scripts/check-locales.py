#!/usr/bin/env python3
"""Verify the bundled UI catalog and glyph coverage."""
import json
from pathlib import Path
import re
import unicodedata

from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[1]
LANGUAGES = "en sl de fr it es pt nl pl cs hr hu ru".split()


def unique(pairs):
    values = {}
    for key, value in pairs:
        if key in values:
            raise ValueError(f"Duplicate localization key {key!r}")
        values[key] = value
    return values


def load(name):
    return json.loads((ROOT / "assets/locales" / name).read_text(encoding="utf-8"),
                      object_pairs_hook=unique)


def chars(strings):
    return {ord(ch) for value in strings for ch in value if not ch.isspace()}


def main():
    messages = load("messages.json")
    formats = load("formats.json")
    assert set(formats) == set(LANGUAGES)
    assert len({row["id"] for row in messages.values()}) == len(messages), "Repeated message ID"
    literal = r'"(?:[^"\\]|\\.)*"'
    direct = re.compile(rf'\.(?:t|say|note)\(\s*({literal})\s*,\s*{literal}')
    used = set()
    for path in (ROOT / "src").rglob("*.rs"):
        for raw in direct.findall(path.read_text(encoding="utf-8")):
            label = json.loads(raw)
            if any(ch.isalpha() for ch in label):
                used.add(label)
    assert not used.difference(messages), f"Missing UI messages: {sorted(used.difference(messages))}"
    all_fonts = set()
    for path in sorted((ROOT / "assets/fonts").glob("*.ttf")):
        with TTFont(path) as font:
            coverage = font.getBestCmap()
            all_fonts.update(coverage)
            print(f"{path.name} · {len(coverage):,} glyph mappings · {path.stat().st_size:,} bytes")
    placeholders = re.compile(r"\{[a-zA-Z0-9_]*\}")
    for language in LANGUAGES:
        translations = []
        unchanged = []
        for label, row in messages.items():
            value = label if language == "en" else row[language]
            assert value.strip(), (language, row["id"], "empty")
            assert unicodedata.normalize("NFC", value) == value, (language, row["id"], "non-NFC")
            assert sorted(placeholders.findall(value)) == sorted(placeholders.findall(label)), (language, row["id"])
            translations.append(value)
            if label == value:
                unchanged.append(row["id"])
        fmt = formats[language]
        assert len(fmt["months"]) == 12 and all(fmt["months"])
        missing = chars([*translations, *fmt["months"]]) - all_fonts
        if missing:
            print(f"{language}: missing glyphs " + " ".join(f"U+{ch:04X}" for ch in sorted(missing)))
        print(f"{language}: {len(translations)} entries, {len(unchanged)} match source, {len(missing)} missing glyphs")
        assert not missing, f"{language} has missing glyphs"


if __name__ == "__main__":
    main()
