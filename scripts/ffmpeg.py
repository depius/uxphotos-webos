#!/usr/bin/env python3
"""Build the pinned native FFmpeg libraries without network access."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tarfile

VERSION = "7.1.6"
ARCHIVE = f"ffmpeg-{VERSION}.tar.xz"
SHA256 = "d1406dea139dba8b99409d78222272fe25fe30cc5dad7e11c70874f45e4ed17f"
LIBS = ("avformat", "avcodec", "swresample", "swscale", "avutil")


def source_archive(root):
    for folder in (root / "third-party", root / ".tools"):
        path = folder / ARCHIVE
        if path.is_file():
            with path.open("rb") as source:
                if hashlib.file_digest(source, "sha256").hexdigest() != SHA256:
                    raise SystemExit(f"FFmpeg archive hash mismatch: {path}")
            return path
    raise SystemExit(f"Supply {ARCHIVE} from https://ffmpeg.org/releases/ in .tools or third-party")


def ffmpeg_env(root, env, arm):
    tools = root / ".tools"
    archive = source_archive(root)
    source = tools / f"ffmpeg-{VERSION}"
    if not (source / "configure").exists():
        with tarfile.open(archive) as tar:
            tar.extractall(tools, filter="data")
    # Zig's glibc 2.19 exports the obsolete sysctl symbol but its Linux
    # headers omit sys/sysctl.h. Match the check to libavutil/cpu.c's include.
    configure = source / "configure"
    text = configure.read_text(encoding="utf-8")
    fixed = text.replace("\ncheck_func  sysctl\n", "\ncheck_func_headers sys/sysctl.h sysctl\n")
    if fixed != text:
        configure.write_bytes(fixed.encode())
    target = "arm" if arm else "host"
    build = tools / f"ffmpeg-build-{target}"
    build.mkdir(parents=True, exist_ok=True)
    result = env.copy()
    result["UXPHOTOS_FFMPEG_SRC"] = str(source)
    result["UXPHOTOS_FFMPEG_LIB"] = str(build)
    if os.name == "nt":
        make = tools / "make-msys/usr/bin"
        result["PATH"] = os.pathsep.join((str(make), result["PATH"]))
        git = Path(shutil.which("git", path=result["PATH"]) or "")
        bash = git.resolve().parent.parent / "bin/bash.exe"
        if not bash.is_file():
            raise SystemExit("Git for Windows with Bash is required to build FFmpeg")
    else:
        bash = shutil.which("bash", path=env["PATH"])
    args = [
        "--disable-everything", "--disable-autodetect", "--disable-network",
        "--disable-programs", "--disable-doc", "--disable-debug", "--disable-shared",
        "--enable-static", "--disable-avdevice", "--disable-avfilter", "--disable-postproc",
        "--disable-asm", "--disable-os2threads",
        "--disable-stripping", "--enable-small", "--enable-gpl", "--enable-version3",
        "--enable-swresample", "--enable-swscale",
        "--enable-demuxer=avi,mov,matroska,mpegts,mpegps,asf",
        "--enable-parser=mpeg4video,mjpeg,h264,hevc,mpegvideo,vc1,aac,mpegaudio,ac3",
        "--enable-decoder=mpeg4,mjpeg,wmv1,wmv3,vc1,wmav2,pcm_s16le,pcm_u8,pcm_s24le,pcm_s32le,pcm_alaw,pcm_mulaw,mp3,mp2,aac,ac3,eac3,alac,flac,vorbis,opus,dca",
        "--enable-bsf=h264_mp4toannexb,hevc_mp4toannexb,extract_extradata",
    ]
    if arm:
        args += ["--enable-cross-compile", "--target-os=linux", "--arch=arm",
                 "--cc=zig cc -target arm-linux-gnueabi.2.19", "--ar=llvm-ar", "--ranlib=llvm-ranlib",
                 "--nm=llvm-nm", "--extra-cflags=-mcpu=cortex_a9 -fPIC -ffunction-sections -fdata-sections"]
    elif os.name == "nt":
        args += ["--enable-cross-compile", "--target-os=mingw32", "--arch=x86_64",
                 "--cc=x86_64-w64-mingw32-clang", "--ar=llvm-ar", "--ranlib=llvm-ranlib", "--nm=llvm-nm",
                 "--windres=llvm-windres", "--extra-cflags=-ffunction-sections -fdata-sections"]
    else:
        args += ["--extra-cflags=-fPIC -ffunction-sections -fdata-sections"]
    config = build / "uxphotos-config.txt"
    recipe = "\n".join([SHA256, "require-header-for-sysctl", "remap-source-paths-v1", *args, ""])
    reconfigure = not config.is_file() or config.read_text() != recipe
    if reconfigure:
        make_config = build / "ffbuild/config.mak"
        if make_config.is_file():
            # Only rebuild generated objects in this project's FFmpeg build directory.
            subprocess.run([bash, "-c", "exec make clean"], cwd=build, env=result, check=True)
        subprocess.run([bash, str((source / "configure").as_posix()), *args], cwd=build, env=result, check=True)
        # FFmpeg records its configure arguments in the library. Keep the
        # machine-specific compiler input out of those arguments.
        prefixes = {source.as_posix(), source.resolve().as_posix()}
        if os.name == "nt" and source.drive:
            prefixes.add("/" + source.drive[0].lower() + source.as_posix()[2:])
        with make_config.open("a", encoding="utf-8") as generated:
            for prefix in sorted(prefixes):
                generated.write(f'\nCFLAGS += "-ffile-prefix-map={prefix}=/ffmpeg-{VERSION}"\n')
        config.write_text(recipe)
    targets = [f"lib{name}/lib{name}.a" for name in LIBS]
    if reconfigure or not all((build / path).is_file() for path in targets):
        subprocess.run([bash, "-c", 'exec make "$@"', "ffmpeg-make", "-j", str(min(12, os.cpu_count() or 2)),
                        *targets], cwd=build, env=result, check=True)
    return result
