#!/usr/bin/env python3
"""Build the normal ARM IPK from a new, offline extraction of its source archive."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

from build import ROOT, make_env


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("archive", type=Path)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--b7-unlock-dev", action="store_true")
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9a-f]{40}", args.commit):
        parser.error("Use the full source commit")
    scratch = Path(tempfile.mkdtemp(prefix="release-check-", dir=ROOT / ".tools"))
    print(f"Fresh build directory: {scratch}", flush=True)
    with tarfile.open(args.archive) as archive:
        archive.extractall(scratch, filter="data")
    source = scratch / ("uxphotos-" + args.commit[:12])
    if (source / "SOURCE-COMMIT").read_text().strip() != args.commit:
        raise SystemExit("The archive revision does not match the requested commit")
    if any((source / name).exists() for name in (".tools", "target", ".git")):
        raise SystemExit("Expected unbuilt source without caches")
    env = make_env()
    for var in ("CARGO_TARGET_DIR", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "UXPHOTOS_BUILD_COMMIT"):
        env.pop(var, None)
    env.update(CARGO_HOME=str(scratch / "empty-cargo"), CARGO_NET_OFFLINE="true")
    if os.name == "nt":
        # Use the SDK's build programs, never its crate cache or its build outputs.
        env["PATH"] = os.pathsep.join((env["PATH"], str(ROOT / ".tools/make-msys/usr/bin")))
    build_target = "b7-unlock-dev" if args.b7_unlock_dev else "arm"
    package_options = ["--b7-unlock-dev"] if args.b7_unlock_dev else []
    for command in (["scripts/build.py", build_target, "--offline"], ["scripts/package.py", *package_options]):
        subprocess.run([sys.executable, *command], cwd=source, env=env, check=True)
    products = list((source / "dist").glob("*.ipk"))
    if len(products) != 1:
        raise SystemExit("Expected one application package")
    with products[0].open("rb") as file:
        digest = hashlib.file_digest(file, "sha256").hexdigest()
    print(f"Vendored application IPK: {products[0]}\nSHA-256: {digest}", flush=True)


if __name__ == "__main__":
    main()
