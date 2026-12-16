#!/usr/bin/env python3
"""Generate synthetic MOV rotation fixtures and check where an autorotating player puts the marker."""

import argparse
import json
import os
from pathlib import Path
import subprocess


def generate(ffmpeg, ffprobe, output, font, reference, presentation_proof, proof_seconds):
    output.mkdir(parents=True, exist_ok=True)
    face = font.as_posix().replace(":", r"\:")
    arrows = ",".join(
        [
            "drawbox=x=0:y=0:w=iw/4:h=ih/4:color=0xff2525:t=fill",
            "drawbox=x=iw*0.8:y=ih*0.66:w=iw*0.17:h=ih*0.2:color=0x2479ff:t=fill",
            f"drawtext=fontfile='{face}':text='↑ UP  /  frame %{{n}}':x=w/4+28:y=h/18:"
            "fontsize=52:fontcolor=white:box=1:boxcolor=black",
        ]
    )

    def run(*arguments):
        subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", *arguments], check=True)

    def encode(path, geometry, rate, bitrate, seconds, raster_filter=""):
        run("-f", "lavfi", "-i", f"testsrc2=size={geometry}:rate={rate}",
            "-f", "lavfi", "-i", "sine=frequency=659:sample_rate=44100", "-t", seconds,
            "-vf", arrows + raster_filter, "-c:v", "libx264", "-threads", "4", "-preset", "ultrafast",
            "-profile:v", "baseline", "-level:v", "4.1", "-refs", "1", "-b:v", bitrate,
            "-pix_fmt", "yuv420p", "-c:a", "aac", "-ac", "1", "-b:a", "64k", path)

    identity = output / "rotation-0.mov"
    encode(identity, "1280x720", "30000/1001", "3M", "5")
    for angle in (90, 180, 270):
        run("-display_rotation:v:0", str(angle), "-i", identity, "-c", "copy", output / f"rotation-{angle}.mov")
    run("-display_hflip:v:0", "-i", identity, "-c", "copy", output / "rotation-mirror.mov")
    if reference:
        source = output / "reference-unrotated.mov"
        encode(source, "1920x1080", "30000/1001", "21.1M", "73")
        try:
            run("-display_rotation:v:0", "180", "-i", source, "-c", "copy", output / "rotation-180-reference.mov")
        finally:
            source.unlink()

    corners = {"rotation-0": "upper left", "rotation-90": "lower left",
               "rotation-180": "lower right", "rotation-270": "upper right",
               "rotation-mirror": "upper right", "rotation-180-reference": "lower right"}
    def check_corner(path, corner, autorotate=True):
        picture = subprocess.check_output([
            ffmpeg, "-v", "error", *([] if autorotate else ["-noautorotate"]), "-i", path, "-vf", "scale=96:96",
            "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"
        ])
        # Sample well inside the asymmetric red corner after FFmpeg applies the matrix.
        markers = {}
        for label, (x, y) in {"upper left": (12, 12), "upper right": (83, 12),
                              "lower left": (12, 83), "lower right": (83, 83)}.items():
            idx = (y * 96 + x) * 3
            r, g, b = picture[idx:idx+3]
            markers[label] = r > 220 and 22 <= g <= 55 and 22 <= b <= 55
        assert [label for label, marked in markers.items() if marked] == [corner], (path.name, corner, markers)

    observations = []
    def metadata(path):
        return json.loads(subprocess.check_output([
            ffprobe, "-v", "error", "-show_entries",
            "format=duration:stream=codec_name,profile,width,height,avg_frame_rate,bit_rate,channels,sample_rate:stream_side_data=rotation,displaymatrix",
            "-of", "json", path
        ]))

    for name, corner in corners.items():
        path = output / (name + ".mov")
        if not path.is_file() and name.endswith("-reference"):
            continue
        check_corner(path, corner)
        check_corner(path, "upper left", autorotate=False)
        observations.append({"fixture": path.name, "red_corner_after_reference_render": corner,
                             "red_corner_in_encoded_raster": "upper left",
                             "metadata": metadata(path)})
    if presentation_proof:
        for angle, inverse, raw_corner in ((0, "", "upper left"), (90, ",transpose=clock", "upper right"),
                                           (180, ",hflip,vflip", "lower right"), (270, ",transpose=cclock", "lower left")):
            encoded = output / "proof-raster.mov"
            corrected = output / f"proof-{angle}.mov"
            encode(encoded, "720x1280" if angle == 180 else "1280x720", "30000/1001", "2M", str(proof_seconds), inverse)
            try:
                run("-display_rotation:v:0", str(angle), "-i", encoded, "-c", "copy", corrected)
            finally:
                encoded.unlink()
            check_corner(corrected, raw_corner, autorotate=False)
            check_corner(corrected, "upper left")
            details = metadata(corrected)
            video = next(stream for stream in details["streams"] if stream["codec_name"] == "h264")
            matrix = video.get("side_data_list", [])
            assert (matrix[0]["rotation"] if matrix else 0) % 360 == angle, (corrected, matrix)
            for label, flags in (("encoded", ["-noautorotate"]), ("display", [])):
                thumbnail = output / f"reference-{angle}-{label}.png"
                run(*flags, "-i", corrected, "-vf", "sidedata=mode=delete:type=DISPLAYMATRIX",
                    "-map_metadata", "-1", "-frames:v", "1", thumbnail)
                check_corner(thumbnail, raw_corner if label == "encoded" else "upper left")
            observations.append({"fixture": corrected.name, "red_corner_in_encoded_raster": raw_corner,
                                 "red_corner_after_reference_render": "upper left", "metadata": details})
    (output / "orientation-readback.json").write_text(json.dumps(observations, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument("--font", type=Path, default=Path(os.environ.get("WINDIR", "C:/Windows")) / "Fonts/consola.ttf")
    parser.add_argument("--reference", action="store_true", help="Also generate the 73-second 1080p iPhone-style workload")
    parser.add_argument("--presentation-proof", action="store_true", help="Generate clips whose marker needs the display matrix to appear upright")
    parser.add_argument("--proof-seconds", type=int, choices=range(5, 21), default=5, metavar="5..20")
    args = parser.parse_args()
    generate(args.ffmpeg, args.ffprobe, args.output, args.font, args.reference, args.presentation_proof, args.proof_seconds)
