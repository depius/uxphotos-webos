#!/usr/bin/env python3
"""Reproduce the standalone Starfish test access units and stereo tone."""
import json
from pathlib import Path
import re
import struct
import subprocess
import tempfile


def main():
    assets = Path(__file__).resolve().parents[1] / "assets" / "test"
    with tempfile.TemporaryDirectory() as folder:
        raw = Path(folder) / "baseline.h264"
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25",
                        "-t", "2", "-an", "-c:v", "libx264", "-pix_fmt", "yuv420p",
                        "-profile:v", "baseline", "-preset", "veryfast", "-x264-params",
                        "threads=1:keyint=25:min-keyint=25:scenecut=0:bframes=0:repeat-headers=1",
                        "-f", "h264", str(raw)], check=True)
        packets = json.loads(subprocess.check_output([
            "ffprobe", "-v", "error", "-show_packets", "-show_entries", "packet=pos,size,flags",
            "-of", "json", str(raw)]))["packets"]
        original = raw.read_bytes()
        start_code = re.compile(b"\x00\x00\x00?\x01")
        with (assets / "mediatest-avc.h264").open("wb") as stream, (assets / "mediatest-avc.au").open("wb") as index:
            for entry in packets:
                pos, count = int(entry["pos"]), int(entry["size"])
                access_unit = start_code.sub(lambda _: b"\x00\x00\x00\x01", original[pos:pos + count])
                stream.write(access_unit)
                index.write(struct.pack("<IB", len(access_unit), "K" in entry["flags"]))
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i",
                    "sine=frequency=440:sample_rate=48000", "-t", "2", "-ac", "2",
                    "-c:a", "pcm_s16le", "-f", "s16le", str(assets / "mediatest-tone.pcm")], check=True)


if __name__ == "__main__":
    main()
