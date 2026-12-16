#!/usr/bin/env python3
"""Archive the exact recorded source revision and Cargo dependency sources."""
import argparse
import gzip
import io
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile

from build import ROOT, make_env
from ffmpeg import source_archive


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--commit")
    args = parser.parse_args()
    env = make_env()
    head = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    commit = args.commit or head
    if not re.fullmatch(r"[a-f0-9]{40}", commit):
        parser.error("expected a full commit SHA")
    if commit != head:
        parser.error("check out the exact requested commit before bundling its dependencies")
    clean = subprocess.check_output(["git", "status", "--porcelain", "--untracked-files=normal"],
                                    cwd=ROOT, text=True).strip()
    if clean:
        raise SystemExit("Commit source changes before creating a corresponding-source bundle")
    source = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=ROOT)
    dest = ROOT / "dist"
    dest.mkdir(exist_ok=True)
    archive = dest / f"uxphotos-source-{commit[:12]}.tar.gz"
    cargo = shutil.which("cargo", path=env["PATH"])
    with tempfile.TemporaryDirectory(prefix="source-", dir=dest) as folder:
        root = Path(folder)
        # Cargo's directory source treats every subdirectory as a registry crate.
        # Keep it separate from path dependencies already present in Git's vendor directory.
        registry = root / "cargo-registry"
        config = subprocess.check_output([cargo, "vendor", "--locked", "--offline", "--versioned-dirs",
                                         str(registry)], cwd=ROOT, env=env, text=True)
        config = re.sub(r'^directory = ".*"$', 'directory = "cargo-registry"', config, flags=re.M).encode()
        distro = f"uxphotos-{commit[:12]}"
        with (archive.open("wb") as file, gzip.GzipFile(filename="", fileobj=file, mode="wb", mtime=0) as compressed,
              tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as tar,
              tarfile.open(fileobj=io.BytesIO(source)) as sources):
            for entry in sources:
                contents = sources.extractfile(entry) if entry.isfile() else None
                entry.name = f"{distro}/{entry.name}"
                tar.addfile(entry, contents)
            for name, data in [("SOURCE-COMMIT", f"{commit}\n".encode()), (".cargo/config.toml", config)]:
                header = tarfile.TarInfo(f"{distro}/{name}")
                header.mode = 0o644
                header.size = len(data)
                tar.addfile(header, io.BytesIO(data))
            ffmpeg = source_archive(ROOT)
            entry = tarfile.TarInfo(f"{distro}/third-party/{ffmpeg.name}")
            entry.mode = 0o644
            entry.size = ffmpeg.stat().st_size
            with ffmpeg.open("rb") as stream:
                tar.addfile(entry, stream)
            for path in sorted(registry.rglob("*")):
                if path.is_file():
                    entry = tarfile.TarInfo(f"{distro}/{path.relative_to(root).as_posix()}")
                    entry.mode = 0o644
                    entry.size = path.stat().st_size
                    with path.open("rb") as stream:
                        tar.addfile(entry, stream)
    print(archive)


if __name__ == "__main__":
    main()
