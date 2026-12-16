#!/usr/bin/env python3
"""Build with pinned Rust, Windows LLVM-MinGW and the ARM glibc 2.19 Zig linker."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
from ffmpeg import ffmpeg_env

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / ".tools"
ARM = "armv7-unknown-linux-gnueabi"
WINDOWS = "x86_64-pc-windows-gnu"


def run(*command, env):
    executable = shutil.which(command[0], path=env["PATH"])
    if executable is None:
        raise SystemExit(f"{command[0]} is required on PATH")
    subprocess.run([executable, *command[1:]], cwd=ROOT, env=env, check=True)


def make_env():
    env = os.environ.copy()
    search = []
    local_rust = TOOLS / "cargo/bin"
    if local_rust.is_dir():
        env.update(CARGO_HOME=str(TOOLS / "cargo"), RUSTUP_HOME=str(TOOLS / "rustup"))
        search.append(local_rust)
    mingw = TOOLS / "llvm-mingw-20251202-msvcrt-x86_64/bin"
    if mingw.is_dir():
        search.append(mingw)
    zig = sorted(TOOLS.glob("zig-*-0.14.1"))
    search.extend(zig)
    env["PATH"] = os.pathsep.join([*(str(p) for p in search), env.get("PATH", "")])
    if os.name == "nt" and shutil.which("x86_64-w64-mingw32-clang", path=env["PATH"]):
        compiler = shutil.which("x86_64-w64-mingw32-clang", path=env["PATH"])
        env["CC_x86_64_pc_windows_gnu"] = compiler
        # Rust's GNU host toolchain supplies libgcc and startup objects with its own ABI.
        rustc = shutil.which("rustc", path=env["PATH"])
        sysroot = Path(subprocess.check_output([rustc, "--print", "sysroot"],
                      cwd=ROOT, env=env, text=True).strip())
        libraries = sysroot / "lib/rustlib" / WINDOWS / "lib/self-contained"
        launcher = TOOLS / "win-link.cmd"
        TOOLS.mkdir(exist_ok=True)
        launcher.write_text(f'@echo off\n"{compiler}" -B"{libraries}" -L"{libraries}" %*\nexit /b %ERRORLEVEL%\n')
        env["CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER"] = str(launcher)
    if "UXPHOTOS_BUILD_COMMIT" not in env:
        source_commit = ROOT / "SOURCE-COMMIT"
        if source_commit.is_file():
            env["UXPHOTOS_BUILD_COMMIT"] = source_commit.read_text(encoding="ascii").strip()
        else:
            result = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, env=env,
                                    text=True, capture_output=True, check=False)
            if result.returncode == 0:
                env["UXPHOTOS_BUILD_COMMIT"] = result.stdout.strip()
    return env


def arm_env(env):
    zig = shutil.which("zig", path=env["PATH"])
    if zig is None:
        raise SystemExit("Zig 0.14.1 is required on PATH for the ARM build")
    version = subprocess.check_output([zig, "version"], env=env, text=True).strip()
    if version != "0.14.1":
        raise SystemExit(f"Expected Zig 0.14.1, found {version}")
    wrapper = ROOT / ("scripts/arm-link.cmd" if os.name == "nt" else "scripts/arm-link.sh")
    if os.name != "nt":
        wrapper.chmod(0o755)
    env["CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_LINKER"] = str(wrapper)
    env["CC_armv7_unknown_linux_gnueabi"] = "zig cc"
    env["CFLAGS_armv7_unknown_linux_gnueabi"] = "-target arm-linux-gnueabi.2.19 -mcpu=cortex_a9"
    env["AR_armv7_unknown_linux_gnueabi"] = shutil.which("llvm-ar", path=env["PATH"]) or "zig ar"
    flags = ["-C", "panic=abort", "-C", "relocation-model=static",
             "-C", "link-arg=-Wl,--as-needed"]
    # Preserve diagnostic source names, without disclosing machine or user paths.
    roots = [(ROOT, "/uxphotos"),
             (Path(env.get("CARGO_HOME", Path.home() / ".cargo")), "/cargo"),
             (Path(env.get("RUSTUP_HOME", Path.home() / ".rustup")), "/rustup"),
             (Path.home(), "/build-home")]
    mappings = {}
    for path, virtual in roots:
        for spelling in (str(path), path.as_posix(), str(path.resolve()), path.resolve().as_posix()):
            mappings.setdefault(spelling, virtual)
    # rustc takes the last matching prefix. Put the most specific prefix last.
    for original in sorted(mappings, key=len):
        flags += ["--remap-path-prefix", f"{original}={mappings[original]}"]
    env["CARGO_ENCODED_RUSTFLAGS"] = chr(31).join(flags)
    env["ZIG_GLOBAL_CACHE_DIR"] = str(TOOLS / "zig-cache")
    env["ZIG_LOCAL_CACHE_DIR"] = str(TOOLS / "zig-local")
    for key in ["ZIG_GLOBAL_CACHE_DIR", "ZIG_LOCAL_CACHE_DIR"]:
        Path(env[key]).mkdir(parents=True, exist_ok=True)
    env["UXPHOTOS_ARM_LINKER"] = str(wrapper)


def build_startup(env):
    stage = ROOT / "target" / ARM / "startup"
    stage.mkdir(parents=True, exist_ok=True)
    common = ["-mcpu=cortex_a9", "-O2", "-Wall", "-Wextra", "-Werror", "-Wl,--strip-debug"]
    dynamic = ["zig", "cc", "-target", "arm-linux-gnueabi.2.19", *common,
               "-Wl,--hash-style=both,-z,now", f"-Wl,-T,{ROOT / 'scripts/arm-glibc219.ld'}"]
    run("zig", "cc", "-target", "arm-linux-musleabi", *common, "-static", "-fno-pie", "-no-pie",
        "-Wl,--build-id=sha1", str(ROOT / "platform/webos/launcher.c"),
        "-o", str(stage / "uxphotos"), env=env)
    for name, mode in [("probe-c", ["-fno-pie", "-no-pie"]), ("probe-c-pie", ["-fPIE", "-pie"])]:
        run(*dynamic, *mode, str(ROOT / "platform/webos/probe.c"), "-o", str(stage / name), env=env)
    run("rustc", "--edition=2021", "--target", ARM, "-C", "panic=abort",
        "-C", "relocation-model=static", "-C", "opt-level=2", "-C", "strip=debuginfo",
        "-C", f"linker={env['UXPHOTOS_ARM_LINKER']}",
        str(ROOT / "platform/webos/probe.rs"), "-o", str(stage / "probe-rust"), env=env)


def build_relay(env):
    stage = ROOT / "target" / ARM / "startup"
    stage.mkdir(parents=True, exist_ok=True)
    run("zig", "cc", "-target", "arm-linux-gnueabi.2.19", "-mcpu=cortex_a9", "-O2", "-Wall", "-Wextra", "-Werror",
        "-fno-pie", "-no-pie", "-Wl,--hash-style=both,-z,now,--strip-debug",
        f"-Wl,-T,{ROOT / 'scripts/arm-glibc219.ld'}", "platform/webos/storage-relay.c",
        "platform/webos/storage-identity.c",
        "-o", str(stage / "uxphotos-storage-relay"), env=env)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("target", choices=["desktop", "arm", "media-test", "b7-unlock-dev", "check"])
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--engineering", action="store_true", help="Build an unpackaged ARM playback regression executable")
    args = parser.parse_args()
    if args.engineering and args.target != "arm":
        parser.error("--engineering is for the arm target")
    env = make_env()
    opts = ["--locked", *(["--offline"] if args.offline else [])]
    if args.target == "check":
        env = ffmpeg_env(ROOT, env, False)
        run("cargo", "fmt", "--", "--check", env=env)
        run("cargo", "clippy", "--all-targets", *opts, "--", "-D", "warnings", env=env)
        run("cargo", "test", *opts, env=env)
        return
    arm = args.target in ("arm", "media-test", "b7-unlock-dev")
    if arm:
        arm_env(env)
    env = ffmpeg_env(ROOT, env, arm)
    extra = ["--no-default-features", "--features", "media-test", "--target-dir", "target/mediatest"] if args.target == "media-test" else []
    if args.target == "b7-unlock-dev":
        extra = ["--features", "dev-package", "--target-dir", "target/b7-unlock-dev"]
    if args.engineering:
        extra = ["--no-default-features", "--features", "engineering", "--target-dir", "target/engineering"]
    run("cargo", "build", "--release", *opts, *(["--target", ARM] if arm else []), *extra, env=env)
    if args.target == "b7-unlock-dev":
        build_startup(env)
    if args.target == "media-test":
        build_relay(env)
    if not arm and os.name == "nt":
        dll = TOOLS / "sdl/SDL2.dll"
        if not dll.is_file():
            raise SystemExit("SDL2.dll is required at .tools/sdl/SDL2.dll. Run the Windows setup script.")
        shutil.copyfile(dll, ROOT / "target/release/SDL2.dll")


if __name__ == "__main__":
    main()
