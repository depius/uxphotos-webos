#!/usr/bin/env python3
"""Reproduce loader startup using a Debian ARM glibc 2.19 initramfs under QEMU."""
import argparse
import gzip
import hashlib
import io
import re
from pathlib import Path
import shutil
import stat
import subprocess
import tarfile

from build import ARM, ROOT, arm_env, build_startup, make_env, run
from package import unpack_ar

LIBC_SHA256 = "0b53023e421022a6b25b0e63cbfe1bd15df01cd41bf8cc62a1de8e375a674ebd"


def initramfs(libc, kernel_init, legacy, fixtures, *, include_startup_probes=True):
    sources = ROOT / "target" / ARM
    entries = {name: (stat.S_IFDIR | 0o755, b"", 0, 0)
               for name in ("dev", "app", "proc", "tmp", "lib", "media", "media/developer", "fixtures", "playback", "incomplete", "modern")}
    if "app/com.github.depius.uxphotos.mediatest/uxphotos.bin" in fixtures:
        entries["app/com.github.depius.uxphotos.mediatest"] = (stat.S_IFDIR | 0o755, b"", 0, 0)
    entries["dev/console"] = (stat.S_IFCHR | 0o600, b"", 5, 1)
    entries["dev/null"] = (stat.S_IFCHR | 0o666, b"", 1, 3)
    members = {key.rstrip("/"): body for key, body in unpack_ar(libc)}
    archive = next(body for key, body in members.items() if key.startswith("data.tar."))
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        for member in tar:
            name = member.name.removeprefix("./")
            if name != "lib" and not name.startswith("lib/"):
                continue
            if member.isfile():
                entry = stat.S_IFREG | member.mode, tar.extractfile(member).read(), 0, 0
            elif member.issym():
                entry = stat.S_IFLNK | 0o777, member.linkname.encode(), 0, 0
            elif member.isdir():
                entry = stat.S_IFDIR | member.mode, b"", 0, 0
            else:
                raise ValueError(f"Unexpected library archive member {name}")
            entries[name] = entry
    paths = {"init": kernel_init, "app/uxphotos.bin": sources / "release/uxphotos", **fixtures}
    if include_startup_probes:
        for name in ("uxphotos", "probe-c", "probe-c-pie", "probe-rust"):
            paths[f"app/{name}"] = sources / "startup" / name
    if legacy:
        paths["app/uxphotos-1.0.0"] = legacy
    entries.update({name: (stat.S_IFREG | 0o755, path.read_bytes(), 0, 0)
                    for name, path in paths.items()})
    entries["TRAILER!!!"] = (0, b"", 0, 0)
    output = bytearray()
    for inode, (name, (mode, data, major, minor)) in enumerate(entries.items(), 1):
        path = name.encode() + b"\0"
        fields = (inode, mode, 0, 0, 1, 0, len(data), 0, 0, major, minor, len(path), 0)
        output.extend(("070701" + "".join(f"{v:08x}" for v in fields)).encode())
        output.extend(path)
        output.extend(b"\0" * (-len(output) % 4))
        output.extend(data)
        output.extend(b"\0" * (-len(output) % 4))
    return gzip.compress(output, mtime=0)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--qemu", type=Path, required=True)
    parser.add_argument("--kernel", type=Path, required=True)
    parser.add_argument("--libc-deb", type=Path, required=True)
    parser.add_argument("--old-binary", type=Path)
    parser.add_argument("--pre-preroll-ipk", type=Path)
    parser.add_argument("--pre-feed-ipk", type=Path)
    parser.add_argument("--pre-acb-ipk", type=Path)
    parser.add_argument("--media-test-binary", type=Path)
    parser.add_argument("--engineering-binary", type=Path, help="Unpackaged ARM fixture executable for native playback probes")
    parser.add_argument("--legacy-fixtures", type=Path, help="Directory of 30-second generated AVI benchmarks")
    parser.add_argument("--compat-fixtures", type=Path, help="Directory of generated PCM MOV and fragmented MP4 fixtures")
    parser.add_argument("--rotation-fixtures", type=Path, help="Directory from generate-rotation-fixtures-120.py")
    parser.add_argument("--presentation-proof", type=Path,
                        help="Corrected fixtures for managed playback and ACB comparison when no legacy rotation directory is supplied")
    parser.add_argument("--output", type=Path, default=ROOT / "dist/qemu-startup.txt")
    args = parser.parse_args()
    if (args.compat_fixtures or args.rotation_fixtures or args.presentation_proof) and not args.engineering_binary:
        parser.error("Media fixture directories require an unpackaged --engineering-binary")
    libc = args.libc_deb.read_bytes()
    if hashlib.sha256(libc).hexdigest() != LIBC_SHA256:
        raise SystemExit("Expected Debian Jessie libc6_2.19-18+deb8u10_armel.deb")
    env = make_env()
    arm_env(env)
    build_startup(env)
    stage = ROOT / "target" / ARM / "startup"
    kernel_init = stage / "qemu-init"
    run("zig", "cc", "-target", "arm-linux-musleabi", "-mcpu=cortex_a9", "-static",
        "-O2", "-Wall", "-Wextra", "-Werror", "platform/webos/qemu-init.c",
        "platform/webos/storage-identity.c",
        "-o", str(kernel_init), env=env)
    fault_library = stage / "qemu-fault-acb.so"
    acb_library = stage / "qemu-healthy-acb.so"
    player_library = stage / "qemu-player.so"
    sdl_library = stage / "qemu-video-sdl.so"
    luna_library = stage / "qemu-video-luna.so"
    glib_library = stage / "qemu-video-glib.so"
    modern_player = stage / "qemu-player-modern.so"
    modern_sdl = stage / "qemu-video-sdl-modern.so"
    shared = ["zig", "cc", "-target", "arm-linux-gnueabi.2.19", "-mcpu=cortex_a9",
              "-shared", "-fPIC", "-O2", "-Wall", "-Wextra", "-Werror"]
    for fixture, name, soname, defines in (
        (fault_library, "acb", "libAcbAPI.so.1", []),
        (acb_library, "acb", "libAcbAPI.so.1", ["-DUX_TEST_HEALTHY"]),
        (player_library, "player", "libplayerAPIs.so.1", []),
        (sdl_library, "sdl", "libSDL2-2.0.so.0", []),
        (luna_library, "bus", "libluna-service2.so.3", []),
        (glib_library, "glib", "libglib-2.0.so.0", []),
        (modern_player, "player", "libplayerAPIs.so.1", ["-DUX_TEST_MODERN"]),
        (modern_sdl, "sdl", "libSDL2-2.0.so.0", ["-DUX_TEST_MODERN"]),
    ):
        run(*shared, *defines, f"platform/webos/qemu-video-{name}.c", f"-Wl,-soname,{soname}",
            "-o", str(fixture), "-ldl", env=env)
    ramdisk = stage / "qemu-initramfs.cpio.gz"
    fixtures = {"fixtures/libAcbAPI.so.1": fault_library, "playback/libAcbAPI.so.1": acb_library,
                "playback/libplayerAPIs.so.1": player_library, "incomplete/libAcbAPI.so.1": acb_library,
                "incomplete/libplayerAPIs.so.1": acb_library, "fixtures/libplayerAPIs.so.1": player_library,
                "playback/libSDL2-2.0.so.0": sdl_library,
                "playback/libluna-service2.so.3": luna_library,
                "playback/libglib-2.0.so.0": glib_library,
                "modern/libSDL2-2.0.so.0": modern_sdl,
                "modern/libplayerAPIs.so.1": modern_player}
    for package, version in ((args.pre_preroll_ipk, "1.0.7"), (args.pre_feed_ipk, "1.0.8"),
                             (args.pre_acb_ipk, "1.0.9")):
        if not package:
            continue
        contents = dict(unpack_ar(package.read_bytes()))
        with tarfile.open(fileobj=io.BytesIO(contents["data.tar.gz"])) as archive:
            baseline = stage / f"uxphotos-{version}"
            baseline.write_bytes(archive.extractfile("usr/palm/applications/com.github.depius.uxphotos/uxphotos.bin").read())
        fixtures[f"app/uxphotos-{version}"] = baseline
    if args.engineering_binary:
        fixtures["app/uxphotos-engineering"] = args.engineering_binary
    if args.media_test_binary:
        fixtures["app/uxphotos-mediatest"] = args.media_test_binary
        prefix = "app/com.github.depius.uxphotos.mediatest"
        fixtures[f"{prefix}/uxphotos.bin"] = args.media_test_binary
        fixtures[f"{prefix}/uxphotos-storage-relay"] = stage / "uxphotos-storage-relay"
    legacy_names = ("legacy-xvid.avi", "legacy-mjpeg.avi", "legacy-extended.avi")
    if args.legacy_fixtures:
        fixtures.update({f"app/{name}": args.legacy_fixtures / name for name in legacy_names})
    compatibility = ("avc-pcm-short.mov", "avc-fragmented.mp4")
    if args.compat_fixtures:
        fixtures.update({f"app/{name}": args.compat_fixtures / name for name in compatibility})
    angles = {0: 0, 90: 270, 180: 180, 270: 90}  # Fixture labels use counterclockwise angles.
    comparison = args.rotation_fixtures or args.presentation_proof
    corrected = comparison is not None and args.rotation_fixtures is None
    if comparison:
        prefix = "proof" if corrected else "rotation"
        for angle in angles:
            name = f"orientation-{angle}.mov"
            fixtures[f"app/{name}"] = comparison / f"{prefix}-{angle}.mov"
    if args.presentation_proof:
        for angle in angles:
            name = f"proof-{angle}.mov"
            fixtures[f"app/{name}"] = args.presentation_proof / name
    ramdisk.write_bytes(initramfs(libc, kernel_init, args.old_binary, fixtures))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    qemu = shutil.which(str(args.qemu))
    if not qemu:
        parser.error("qemu-system-arm was not found at --qemu or on PATH")
    command = [qemu, "-M", "virt", "-cpu", "cortex-a15", "-m", "512", "-nic", "none",
               "-display", "none", "-monitor", "none", "-serial", "stdio", "-no-reboot",
               "-kernel", str(args.kernel.resolve()), "-initrd", str(ramdisk),
               "-append", "console=ttyAMA0 rdinit=/init quiet panic=1"]
    with args.output.open("wb") as out:
        timeout = 540 if args.compat_fixtures or args.legacy_fixtures or args.presentation_proof else 420
        subprocess.run(command, stdout=out, stderr=subprocess.STDOUT, timeout=timeout, check=True)
    log = args.output.read_text(errors="replace")
    expected = ["Debian GLIBC 2.19", "[GUEST] storage executable inode and ancestor protection exit=0",
                "[GUEST] C ET_EXEC exit=0", "[GUEST] C PIE with adjacent relocations exit=0",
                "[GUEST] minimal Rust/dlopen exit=0", "[PROBE 04]",
                "[GUEST] same-PID launcher and full Rust app exit=0",
                "[GUEST] direct manifest native payload exit=0",
                "[GUEST] supervised launcher and full Rust app exit=0", "[BOOT] Child exit status 0",
                "[GUEST] video with missing firmware libraries exit=0",
                "[GUEST] video native fault isolation exit=0",
                "[GUEST] video with missing Starfish symbols exit=0",
                "Missing symbol _ZN17StarfishMediaAPIsC1EPKc",
                "[GUEST] video constructor exit zero exit=0", "Entering Starfish constructor C1 outcome=Some(VideoInitialization)",
                "[GUEST] managed media constructor exit zero exit=0",
                "[GUEST] managed media recovery after constructor exit exit=0",
                "Interrupted managed playback blocked for this launch",
                "[GUEST] video constructor exit nonzero exit=0", "Native media helper exit code Some(37)",
                "[GUEST] video missing media registration exit=0", "Starfish returned no usable media identity",
                "SDL video subsystem initialized", "Luna managed by firmware pipeline", "Starfish constructor C1 returned",
                "[crash] Native media helper terminated by signal 11",
                "[GUEST] video BUFFERSTREAM fixture exit=0", "Container MOV video Hevc",
                "Container MP4 video H264", "Container MOV video H264", "Aac audio rate 44100 channels 2",
                "geometry 1920x1080 fps_milli 30000",
                "Hevc profile 2 depth 10 geometry 1920x1080 fps_milli 29977",
                "H264 profile 100 depth 8 geometry 1920x1440 fps_milli 30000",
                "geometry 3840x2160 fps_milli 60000",
                "[GUEST] modern SDL window and CXX11 fixture exit=0",
                "Starfish / SDL exported window", "Resolved CXX11 Starfish Feed",
                "Entering Starfish destruction after unload fence",
                "video Load low byte rejected exit=0", "Native Load returned accepted false",
                "video Load completion timeout exit=0", "Startup deadline expired at load completion",
                "video initial Feed timeout exit=0", "Startup deadline expired at initial compressed feed",
                "video first frame timeout exit=0", "Startup deadline expired at first decoded frame",
                "video native decoder error exit=0", "Firmware reported a decoder error",
                "video asynchronous GLib load exit=0", "Serving the default GLib context without blocking SDL",
                "video query Load completion exit=0", "Firmware isLoadCompleted true before callback",
                "Callback event 0x4a id 74", "Requesting Play after LOADCOMPLETED",
                "B7 strict prerelease preroll lifecycle exit=0", "Feed before LOADCOMPLETED",
                "ACB zero status with acknowledged presentation exit=0",
                "ACB detached presentation timeout exit=1", "Embedded fixture failed PresentationTimeout",
                "AcbAPI_setSinkType MAIN status 0 proceeding to LOADED",
                "AcbAPI_setState state 1 status -3",
                "native AVC and PCM AVI fixture exit=0", "Container AVI video H264",
                "native elementary Feed probe exit=0",
                "Embedded video-only, PCM and MP4 fixtures reached frame and safe cancellation",
                "Native Feed result Ok within",
                "Reissuing Play after LOADCOMPLETED", "PLAYING callback received",
                "First PCM audio packet accepted", "Container Matroska video H264", "PcmS16Le audio rate",
                "Container WebM video Vp9", "No supported audio track. Playing video only",
                "Firmware accepted keyframe seek", "Firmware unload confirmed",
                "[GUEST] ARM panorama CPU benchmark exit=0", "panorama-a 2926x1280", "panorama-b 3234x1280",
                "[GUEST] finished"]
    if args.engineering_binary:
        expected.append("[GUEST] protected login storage exit=0")
        expected.append("Protected login migration encryption tamper rejection and deletion passed")
        expected.append("FFmpeg software video and queued PCM exit=0")
        expected.append("Private HTTPS certificate workflow exit=0")
        expected.append("unprivileged private storage capability exit=0")
        expected.append("Storage classification and capability checks passed")
        expected.append("Reboot normalization fixture recovered state, retired credentials and retained anchored SQLite")
        expected.append("Atomic settings survived process exit before rename")
    if args.compat_fixtures:
        expected.extend(["[GUEST] MOV PCM compatibility exit=0", "[GUEST] fragmented MP4 compatibility exit=0",
                         "PcmS16Le audio rate 44100 channels 1", "FFmpeg compatibility index selected for native hardware decoding",
                         "Synthetic native fixture reached EOS with audio"])
    if args.media_test_binary:
        expected.append("[GUEST] authenticated storage relay exit=0")
    missing = [marker for marker in expected if marker not in log]
    if args.presentation_proof:
        marker = "[GUEST] production ACB sequence lifecycle exit=0"
        if marker not in log:
            missing.append(marker)
        else:
            for angle in angles:
                success = f"Managed ACB rotation fixture angle={angle} completed"
                count = 2 if angle == 0 else 1
                if log.count(success) != count:
                    missing.append(f"{success} expected {count} time(s)")
            section = log.split(marker, 1)[1].split("[GUEST] ACB detached presentation timeout started", 1)[0]
            for turns, w in ((0, 1920), (3, 1920), (2, 607), (1, 1920), (0, 1920)):
                window = f"x {656 if w == 607 else 0} y 0 size {w}x1080"
                for step in (f"Late ACB presentation turns={turns} position_ticks=2", f"rotation_type=number rotation=Some({turns * 90})",
                             f"Entering AcbAPI_setDisplayWindow {window}", "Entering AcbAPI_setState foreground state 2",
                             "Firmware accepted Pause request", "Firmware accepted keyframe seek",
                             "Firmware accepted Resume request", "Firmware unload confirmed"):
                    _, found, section = section.partition(step)
                    if not found:
                        missing.append(f"Production sequence missing ordered step {step}")
                        break
    if comparison:
        for angle, clockwise in angles.items():
            modes = ("descriptor", "sequence") if angle == 180 else ("descriptor",)
            for mode in modes:
                result = f"[GUEST] rotation {angle} {mode} exit=0"
                if result not in log:
                    missing.append(result)
                    continue
                section = log.split(result, 1)[1].split("started", 1)[0]
                submitted = clockwise if mode == "descriptor" else 0
                encoded_portrait = corrected and angle != 0
                portrait = encoded_portrait != (submitted in (90, 270))
                window = "x 656 y 0 size 607x1080" if portrait else "x 0 y 0 size 1920x1080"
                order = (f"mode={mode.title()} turns={clockwise // 90} position_ticks=2",
                         f"rotation_type=number rotation=Some({submitted})",
                         f"Entering AcbAPI_setDisplayWindow {window}",
                         "Entering AcbAPI_setState foreground state 2",
                         "First frame reported and native presentation ready",
                         "Firmware accepted Pause request",
                         "Firmware accepted keyframe seek",
                         "Firmware accepted Resume request",
                         "Synthetic native fixture reached EOS with audio")
                for marker in order:
                    _, found, section = section.partition(marker)
                    if not found:
                        missing.append(f"{result}: missing ordered marker {marker}")
                        break
    if args.legacy_fixtures:
        for name in legacy_names:
            for marker in (f"[GUEST] /app/{name} exit=0", f"{name} avi"):
                if marker not in log:
                    missing.append(marker)
    if args.old_binary:
        missing.extend(marker for marker in
                       ("[GUEST] 1.0.0 release signal=11", "[GUEST] supervised original release exit=139",
                        "[BOOT] Child terminated by signal 11")
                       if marker not in log)
    if args.pre_preroll_ipk:
        for marker in ("1.0.7 strict preroll baseline exit=1", "B7 strict prerelease preroll lifecycle exit=0"):
            if marker not in log:
                missing.append(marker)
    if args.pre_feed_ipk and "1.0.8 wrapped Feed baseline exit=1" not in log:
        missing.append("1.0.8 wrapped Feed baseline exit=1")
    if args.pre_acb_ipk and "1.0.9 ACB zero status baseline exit=1" not in log:
        missing.append("1.0.9 ACB zero status baseline exit=1")
    if args.media_test_binary and "independent native media diagnostic exit=0" not in log:
        missing.append("independent native media diagnostic exit=0")
    if args.media_test_binary:
        for marker in ("packaged Media Test pointer and OK workflow exit=0", "Selected fixture 1 H.264",
                       "Selected fixture 2 H.264", "Selected fixture 3 H.264", "Selected fixture 4 H.264",
                       "Media stream opened with verified HTTP 206",
                       "Loopback HTTP fixture reached first frame",
                       "[mediatest] Firmware reported first frame", "Back requested fixture cancellation",
                       "FFmpeg software video and queued PCM exit=0",
                       "Legacy software fixture 8 reached EOS.",
                       "collected /tmp/diagnostic-menu/media.log"):
            if marker not in log:
                missing.append(marker)
    if missing:
        raise SystemExit(f"Missing expected guest results {missing}: {args.output}")
    if re.search(r"http://127\.0\.0\.1:|[?&](?:SynoToken|_sid|_sharing_id)=", log, re.I):
        raise SystemExit(f"A media address or authorization query leaked into {args.output}")
    print(args.output)


if __name__ == "__main__":
    main()
