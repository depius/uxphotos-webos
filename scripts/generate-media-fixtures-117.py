#!/usr/bin/env python3
"""Generate synthetic compatibility clips outside the production asset tree."""
import argparse
import os
from pathlib import Path
import subprocess


def generate(ffmpeg, folder, font):
    folder.mkdir(parents=True, exist_ok=True)
    font = str(font.as_posix()).replace(":", r"\:")
    numbered = f"drawtext=fontfile='{font}':text='%{{n}}':x=16:y=16:fontsize=24:fontcolor=white:box=1:boxcolor=black"

    def run(*args):
        subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y", "-filter_threads", "2", *args], check=True)

    def scene(size, fps, audio, seconds):
        return ["-f", "lavfi", "-i", f"testsrc2=size={size}:rate={fps}", "-f", "lavfi", "-i", audio,
                "-map_metadata", "-1", "-vf", numbered, "-t", seconds]

    def avc(rate, fps):
        return ["-c:v", "libx264", "-threads", "3", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
                "-profile:v", "baseline", "-level:v", "4.1", "-bf", "0", "-refs", "1", "-g", str(fps),
                "-b:v", rate, "-maxrate", rate, "-bufsize", rate, "-x264-params", "nal-hrd=cbr"]

    mono = "sine=frequency=659:sample_rate=44100"
    run(*scene("1280x720", 30, mono, "49.567"), *avc("23300k", 30),
        "-c:a", "pcm_s16le", "-tag:a", "sowt", "-ac", "1", str(folder / "avc-pcm.mov"))
    run("-i", str(folder / "avc-pcm.mov"), "-t", "3.25", "-c", "copy", str(folder / "avc-pcm-short.mov"))
    run(*scene("1280x720", 30, mono, "3"), *avc("2000k", 30),
        "-c:a", "pcm_s16be", "-tag:a", "twos", str(folder / "avc-pcm-be.mov"))
    ordinary = str(folder / "avc-aac.mov")
    run(*scene("1920x1080", 24, mono, "9.337"), *avc("21700k", 24),
        "-c:a", "aac", "-b:a", "64k", "-ac", "1", ordinary)
    for extension, period in (("mp4", "1000000"), ("mov", "1800000")):
        run("-i", ordinary, "-c", "copy", "-movflags", "+empty_moov+default_base_moof+frag_keyframe",
            "-frag_duration", period, str(folder / f"avc-fragmented.{extension}"))
    run("-display_rotation:v:0", "90", "-i", ordinary, "-c", "copy", "-movflags", "+faststart",
        str(folder / "avc-rotation.mov"))
    stereo = "aevalsrc=0.12*sin(2*PI*440*t)|0.1*sin(2*PI*660*t):sample_rate=44100"
    run(*scene("352x288", 15, stereo, "27.933"), "-c:v", "wmv1", "-b:v", "636k",
        "-c:a", "wmav2", "-b:a", "64k", "-ac", "2", str(folder / "wmv1-wmav2.wmv"))
    pulse = "aevalsrc=if(lt(mod(t\\,1)\\,0.12)\\,0.12*sin(2*PI*660*t)\\,0):sample_rate=11024"
    run(*scene("320x240", 15, pulse, "30"), "-c:v", "mjpeg", "-threads", "2", "-pix_fmt", "yuvj422p",
        "-q:v", "5", "-b:v", "1053k", "-c:a", "pcm_u8", "-ac", "1", "-ar", "11024",
        "-metadata", "encoder=UxPhotos synthetic Canon-style fixture", str(folder / "mjpeg-pcm-11024.avi"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--font", type=Path, default=Path(os.environ.get("WINDIR", "C:/Windows")) / "Fonts/consola.ttf")
    args = parser.parse_args()
    if not args.font.is_file():
        parser.error("a monospace TTF is required for the synthetic frame numbers")
    generate(args.ffmpeg, args.output, args.font)
