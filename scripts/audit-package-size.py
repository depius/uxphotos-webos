#!/usr/bin/env python3
"""Attribute exact packaged bytes and embedded Rust/native resources by release."""
import argparse
import gzip
import hashlib
import io
import struct
import subprocess
import tarfile
from pathlib import Path

from package import unpack_ar

COMPONENTS = ("assets/fonts/", "assets/locales/", "assets/demo/", "assets/test/",
              "assets/brand/", "assets/world-", "packaging/webos/")


def git(*args):
    return subprocess.check_output(["git", *args])


def elf_sections(data):
    if not data.startswith(b"\x7fELF\x01\x01"):
        return {}
    offset, = struct.unpack_from("<I", data, 32)
    stride, count, string_index = struct.unpack_from("<HHH", data, 46)
    sections = [struct.unpack_from("<IIIIII", data, offset + i * stride) for i in range(count)]
    start = sections[string_index][4]
    return {data[start + name:data.index(0, start + name)].decode(): size
            for name, kind, _, _, _, size in sections if kind != 8}


def audit(package):
    parts = dict(unpack_ar(package.read_bytes()))
    with tarfile.open(fileobj=io.BytesIO(parts["data.tar.gz"])) as archive:
        files = {f.name: archive.extractfile(f).read() for f in archive.getmembers() if f.isfile()}
    build = next(data for path, data in files.items() if path.endswith("/build-info.txt"))
    commit = next(line[7:] for line in build.decode().splitlines() if line.startswith("commit="))
    executable = next(data for path, data in files.items() if path.endswith("/uxphotos.bin"))
    paths = git("ls-tree", "-r", "--name-only", commit).decode().splitlines()
    print(f"\n{package.name} · {commit}")
    print(f"IPK {package.stat().st_size:,} bytes / installed {sum(map(len, files.values())):,} bytes / executable {len(executable):,} bytes")
    print(f"Compressed data.tar.gz: {len(parts['data.tar.gz']):,} bytes")
    print("Largest installed files:")
    for path, data in sorted(files.items(), key=lambda pair: -len(pair[1]))[:12]:
        print(f"  {len(data):>12,}  {path.split('/', 4)[-1]}")
    recipe = next((data for path, data in files.items() if path.endswith("/FFmpeg-build.txt")), b"")
    print(f"Embedded static FFmpeg recipe SHA-256: {hashlib.sha256(recipe).hexdigest()}")
    print("ELF sections (file bytes):")
    for path, data in files.items():
        if sections := elf_sections(data):
            debug = sum(size for name, size in sections.items() if name.startswith((".debug", ".zdebug")))
            symbols = sum(sections.get(name, 0) for name in (".symtab", ".strtab"))
            print(f"  {path.split('/', 4)[-1]}: debug {debug:,}, symbols {symbols:,}, "
                  f"text {sections.get('.text', 0):,}, rodata {sections.get('.rodata', 0):,}")
    seen = set()
    found = 0
    print("Unique embedded resources (uncompressed bytes / gzip in isolation):")
    for path in paths:
        if not path.startswith(COMPONENTS):
            continue
        data = git("show", f"{commit}:{path}")
        if path.endswith(".json") and data not in executable:
            data = data.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")
        if len(data) < 128 or data not in executable:
            continue
        if data in seen:
            print(f"  duplicate source of previously accounted asset: {path}")
            continue
        seen.add(data)
        copies = executable.count(data)
        installed_copies = sum(entry == data for entry in files.values())
        found += copies * len(data)
        extra = f" ({copies} embedded, {installed_copies} standalone)" if copies > 1 or installed_copies else ""
        print(f"  {len(data):>12,} / {len(gzip.compress(data, mtime=0)):>10,}  {path}{extra}")
    print(f"Other executable contents (code, smaller/generated data and ELF overhead): {len(executable)-found:,} bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("packages", type=Path, nargs="+")
    for filename in parser.parse_args().packages:
        audit(filename)
