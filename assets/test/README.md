# Synthetic regression media

The clips are generated from FFmpeg sources. They include AAC-LC and B-frame video in a fast-start AVC MP4, a HEVC MOV with its metadata at the tail, and a 4K60 HEVC MP4. The MOV has a QuickTime container and does not contain sample material from an actual iPhone.

```powershell
ffmpeg -v error -y -f lavfi -i 'smptebars=size=1920x1080:rate=30' -f lavfi -i 'sine=frequency=880:sample_rate=48000' -t 1.25 -c:v libx264 -threads 1 -g 15 -pix_fmt yuv420p -c:a aac -movflags +faststart assets/test/avc-aac.mp4
ffmpeg -v error -y -i assets/test/avc-aac.mp4 -c:v copy -c:a aac -ac 2 -ar 44100 assets/test/avc-aac-stereo.mov
ffmpeg -v error -y -f lavfi -i 'testsrc2=size=96x64:rate=24' -f lavfi -i 'sine=frequency=880:sample_rate=48000' -t 1.25 -c:v libx265 -x265-params 'pools=1:frame-threads=1:log-level=error' -g 12 -tag:v hvc1 -pix_fmt yuv420p -c:a aac assets/test/hevc-aac.mov
ffmpeg -v error -y -f lavfi -i 'smptebars=size=3840x2160:rate=60' -f lavfi -i 'sine=frequency=440:sample_rate=44100' -t 1.25 -c:v libx265 -preset ultrafast -x265-params 'pools=1:frame-threads=1:log-level=error' -g 30 -tag:v hvc1 -pix_fmt yuv420p -c:a aac -movflags +faststart assets/test/hevc-uhd60-aac.mp4
ffmpeg -v error -f lavfi -i 'color=c=gray:s=1920x1080:r=29977/1000' -f lavfi -i 'sine=frequency=440:sample_rate=44100' -t 2 -c:v libx265 -pix_fmt yuv420p10le -profile:v main10 -preset ultrafast -x265-params 'pools=1:frame-threads=1:keyint=30:min-keyint=30:bframes=0:log-level=error' -tag:v hvc1 -c:a aac -ac 2 -movflags +faststart assets/test/hevc-main10-1080p.mov
ffmpeg -v error -f lavfi -i 'color=c=gray:s=1920x1440:r=30' -t 2 -c:v libx264 -pix_fmt yuv420p -profile:v high -preset veryfast -x264-params 'threads=2:keyint=30:min-keyint=30:bframes=0' -an -movflags +faststart assets/test/avc-video-only-1440p.mp4
ffmpeg -v error -y -i assets/test/avc-aac.mp4 -t 0.6 -map 0:v:0 -map 0:a:0 -c:v copy -c:a pcm_s16le -ac 1 assets/test/avc-pcm.mkv
ffmpeg -v error -y -f lavfi -i 'testsrc2=size=128x72:rate=25' -t 0.6 -c:v libvpx-vp9 -pix_fmt yuv420p -g 10 -an assets/test/vp9-video-only.webm
```

`progressive-oriented.jpg` was generated with Pillow as an 80 × 48 progressive JPEG. Its left half is red, its right half is blue and its EXIF orientation is 6 (90° clockwise).

## Synthetic TLS fixtures

All PEM files in this directory are public test data. The four leaf keys are deliberately non-secret. Never import these test authorities into a device trust store or use these keys on a server outside the isolated tests.

- `nas-pin-one-*` and `nas-pin-two-*` exercise loopback certificate review, persistence and certificate replacement.
- `nas-private-leaf.pem` and its matching key exercise a synthetic private-CA endpoint. The test issuer is `nas-private-test-ca.pem`.
- `pairing-fixture-*` and `pairing-ca.pem` exercise a localhost-only pairing fixture. This does not enable phone sign-in on the TV.

Neither CA signing key is included. These files are retained for offline regression tests and must not be embedded in the production IPK.

Run `python scripts/generate-media-test.py` with FFmpeg and ffprobe on PATH to reproduce the standalone diagnostics. It generates 50 Baseline H.264 frames at 640 × 360 and 25 fps with SPS/PPS at both random-access points. The `.au` index stores each four-byte-start-code access unit's length as a little-endian 32-bit integer followed by a keyframe flag. The accompanying two-second 440 Hz PCM fixture is 48 kHz stereo S16LE.

The bounded AVI test remuxes those Annex B access units and the PCM tone. The input and output clock are explicit so FFmpeg writes a 25 fps AVI stream header.

```powershell
ffmpeg -v error -y -r 25 -i assets/test/mediatest-avc.h264 -f s16le -ar 48000 -ac 2 -i assets/test/mediatest-tone.pcm -t 0.6 -c:v copy -r 25 -c:a pcm_s16le -f avi assets/test/avc-pcm.avi
```
