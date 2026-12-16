#!/usr/bin/env python3
"""Generate numbered orientation, WMV1 and Canon-style test videos locally."""

import argparse
import os
from pathlib import Path
import subprocess


def generate(ffmpeg, folder, font):
    folder.mkdir(parents=True, exist_ok=True)
    font = font.as_posix().replace(":", r"\:")
    numbered = f"drawtext=fontfile='{font}':text='TOP LEFT / frame %{{n}}':x=16:y=16:fontsize=24:fontcolor=white:box=1:boxcolor=black"

    def run(*args):
        subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-filter_threads", "2", *args], check=True)

    def scene(geometry, rate, audio, duration, filters=numbered):
        return ["-f", "lavfi", "-i", f"testsrc2=size={geometry}:rate={rate}",
                "-f", "lavfi", "-i", audio, "-map_metadata", "-1", "-vf", filters, "-t", duration]

    identity = str(folder / "orientation-0.mov")
    run(*scene("1920x1080", "30000/1001", "sine=frequency=659:sample_rate=44100", "8"),
        "-c:v", "libx264", "-preset", "ultrafast", "-threads", "3", "-profile:v", "baseline",
        "-level:v", "4.1", "-pix_fmt", "yuv420p", "-refs", "1", "-b:v", "21100k",
        "-c:a", "aac", "-ac", "1", "-b:a", "64k", identity)
    for angle in (90, 180, 270):
        run("-display_rotation:v:0", str(angle), "-i", identity, "-c", "copy", str(folder / f"orientation-{angle}.mov"))
        run("-display_rotation:v:0", str(angle), "-i", identity, "-c", "copy",
            "-movflags", "+empty_moov+default_base_moof+frag_keyframe", "-frag_duration", "1000000",
            str(folder / f"orientation-fragmented-{angle}.mp4"))
    run("-display_hflip:v:0", "-i", identity, "-c", "copy", str(folder / "orientation-mirror.mov"))

    stereo = "aevalsrc=0.12*sin(2*PI*440*t)|0.1*sin(2*PI*660*t):sample_rate=44100"
    run(*scene("352x288", "15", stereo, "19.466"), "-c:v", "wmv1", "-b:v", "636k",
        "-c:a", "wmav2", "-b:a", "64k", "-ac", "2", str(folder / "wmv1-wmav2.wmv"))

    pulse = r"aevalsrc=if(lt(mod(t\,1)\,0.12)\,0.12*sin(2*PI*660*t)\,0):sample_rate=11024"
    for duration, name in [("48.233", "48s"), ("76", "76s")]:
        filters = f"noise=alls=10:allf=t+u:all_seed=118,{numbered}"
        run(*scene("640x480", "30", pulse, duration, filters), "-c:v", "mjpeg", "-threads", "2",
            "-pix_fmt", "yuvj422p", "-q:v", "3", "-c:a", "pcm_u8", "-ac", "1", "-ar", "11024",
            str(folder / f"mjpeg-640-11024-{name}.avi"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--font", type=Path, default=Path(os.environ.get("WINDIR", "C:/Windows")) / "Fonts/consola.ttf")
    args = parser.parse_args()
    if not args.font.is_file():
        parser.error("a monospace TTF is required for the synthetic frame numbers")
    generate(args.ffmpeg, args.output, args.font)
