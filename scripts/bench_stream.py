#!/usr/bin/env python3
"""Replay the same container and packet reads through both HTTP range strategies."""
import os
from build import ROOT, make_env, run
from ffmpeg import ffmpeg_env


def main():
    env = ffmpeg_env(ROOT, make_env(), False)
    fixtures = []
    for seconds in (30, 125):
        clip = ROOT / ".tools" / f"stream-{seconds}-s.mp4"
        clip.parent.mkdir(exist_ok=True)
        run("ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc2=size=960x540:rate=30",
            "-f", "lavfi", "-i", "sine=frequency=880:sample_rate=48000",
            "-t", str(seconds), "-c:v", "libx264", "-preset", "ultrafast",
            "-threads:v", "4", "-g", "60", "-c:a", "aac", "-ac", "2",
            "-b:a", "128k", "-movflags", "+faststart", str(clip), env=env)
        fixtures.append(clip)
    env["UXPHOTOS_STREAM_FIXTURES"] = os.pathsep.join(map(str, fixtures))
    run("cargo", "test", "--locked", "--offline", "benchmark_range_transport",
        "--", "--ignored", "--nocapture", env=env)


if __name__ == "__main__":
    main()
