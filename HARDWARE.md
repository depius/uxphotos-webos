# Hardware and display limits

UxPhotos targets an ARMv7 native application environment with the 32-bit soft-float loader, firmware SDL2 and an accelerated OpenGL ES renderer. The CPU name printed on a TV specification sheet is not enough to determine which application ABI or rendering surface the firmware exposes.

## Reference observations

The 2017 LG OLED B7 running webOS 3.9.0 exposed SDL 2.0.4, Wayland and an OpenGL ES 2 renderer to earlier builds. The physical display was 3840 × 2160. The measured application surface was **1920 × 1080**. Enlarging the source photograph does not create extra output pixels. The native video plane is a separate path.

A previous B7 build also showed a transient startup memory peak above 600,000 KiB RSS. That was a historical sample, not the steady-state requirement of this candidate. RSS includes shared mappings. Do not estimate an app's private memory use from that number alone.

## Comparing results

Record the UxPhotos build digest, platform version, model, installation mode and actual drawable size. Identify whether a result comes from a real TV, the Windows simulator, an ARM guest or a firmware inventory. Keep video codec, audio, input, background/resume and saved-state observations separate.

See the [consolidated compatibility matrix](docs/COMPATIBILITY.md) and [known limitations](KNOWN-ISSUES.md).
