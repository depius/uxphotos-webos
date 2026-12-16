#!/usr/bin/env python3
"""Curate unmodified simulator captures and export a labeled shot montage."""
import argparse
from pathlib import Path
import shutil
import struct
import subprocess

SHOTS = (
    ("01-home", "screen", "home"),
    ("02-timeline", "screen", "timeline"),
    ("03-albums", "screen", "albums"),
    ("04-people", "screen", "people"),
    ("05-places", "dark", "places"),
    ("06-shared-space", "screen", "shared-space"),
    ("07-shared-with-me", "screen", "shared-with-me"),
    ("08-landscape-viewer", "screen", "viewer"),
    ("09-portrait-viewer", "screen", "viewer-portrait"),
    ("10-video-player", "screen", "video"),
    ("11-photo-frame", "screen", "digital-frame"),
    ("12-dark-theme", "dark", "home"),
    ("13-light-theme", "light", "home"),
    ("14-settings", "screen", "settings"),
    ("15-connection", "screen", "server"),
    ("16-about", "dark", "about"),
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("screens", type=Path)
    parser.add_argument("appearance", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    roots = {"screen": args.screens.resolve(), "dark": args.appearance.resolve() / "dark",
             "light": args.appearance.resolve() / "light"}
    pairs = [(name, roots[folder] / (stem + ".png")) for name, folder, stem in SHOTS]
    for name, path in pairs:
        with path.open("rb") as file:
            header = file.read(24)
        if (header[:8] != b"\x89PNG\r\n\x1a\n" or len(header) != 24
                or struct.unpack(">II", header[16:]) != (1920, 1080)):
            raise SystemExit(f"{name}: expected an original 1920 x 1080 PNG")
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    for name, path in pairs:
        shutil.copyfile(path, out / (name + ".png"))
    (out / "ABOUT-CAPTURES.txt").write_text(
        "UxPhotos Windows simulator, existing Demo Mode and blank connection.\n"
        "The MP4 montage is a cut of original stills, not an interaction recording.\n"
        "The sidebar MP4 uses consecutive native simulator frames, sampled at 25 FPS.\n"
        "No physical television footage or hardware-decoder claim.\n",
        encoding="utf-8",
    )
    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg is None:
        print("Saved the stills. FFmpeg is not on PATH; no MP4 was encoded.")
        return
    shots = [name for name, _ in pairs if name != "15-connection"]
    playlist = out / "stills.ffconcat"
    playlist.write_text("ffconcat version 1.0\n"
                        + "".join(f"file '{name}.png'\nduration 3.2\n" for name in shots)
                        + f"file '{shots[-1]}.png'\n", encoding="ascii")
    encode = [ffmpeg, "-nostdin", "-v", "error", "-n"]
    quality = ["-c:v", "libx264", "-preset", "fast", "-crf", "20",
               "-pix_fmt", "yuv420p", "-movflags", "+faststart", "-an"]
    subprocess.run([*encode, "-f", "concat", "-safe", "1", "-i", playlist.name,
                    "-vf", "fps=60", *quality, "UxPhotos-Demo-Still-Montage.mp4"], cwd=out, check=True)
    frames = roots["screen"] / "sidebar-frames"
    subprocess.run([*encode, "-framerate", "25", "-i", str(frames / "%02d.png"),
                    *quality, "UxPhotos-Demo-Sidebar-Replay.mp4"], cwd=out, check=True)
    print(f"Saved {len(pairs)} stills, montage and sidebar replay.")


if __name__ == "__main__":
    main()
