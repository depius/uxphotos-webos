#!/usr/bin/env python3
"""Verify ARM linkage and assemble a deterministic native webOS IPK."""
import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import struct
import subprocess
import tarfile

from build import ROOT, ARM, make_env
from legacy_elf import Elf

DEST = ROOT / "dist"
BINARY = ROOT / "target" / ARM / "release/uxphotos"
STARTUP = ROOT / "target" / ARM / "startup"
PROBES = {"uxphotos": "static", "probe-c": "exec", "probe-c-pie": "pie-probe", "probe-rust": "exec"}
ASSETS = ROOT / "packaging/webos"
EPOCH = 1262304000


def output(*cmd, env=None):
    return subprocess.check_output(cmd, cwd=ROOT, env=env, text=True, encoding="utf-8")


def version(value):
    return tuple(int(n) for n in value.split("."))


def elf(binary, reader, mode="exec", objdump=None):
    body = binary.read_bytes()
    try:
        policy = Elf(body).enforce(mode)
    except ValueError as error:
        raise SystemExit(f"{binary.name}: {error}") from error
    if body[:6] != b"\x7fELF\x01\x01" or body[18:20] != b"\x28\x00":
        raise SystemExit("Expected an ARM little-endian ELF32 executable")
    flags = struct.unpack_from("<I", body, 36)[0]
    if flags & 0xff000600 != 0x05000200:
        raise SystemExit(f"Expected ARM EABI5 soft float. Found {flags:#x}")
    program = output(reader, "-l", str(binary))
    dynamic = output(reader, "-d", str(binary))
    versions = output(reader, "-V", str(binary))
    attributes = output(reader, "-A", str(binary))
    imported = set(re.findall(r"Name:\s+((?:GLIBC|GLIBCXX|CXXABI)_[A-Z0-9._]+)", versions))
    libc_versions = {s.removeprefix("GLIBC_") for s in imported if s.startswith("GLIBC_")}
    if ((mode != "static" and not libc_versions)
            or any(not re.fullmatch(r"\d+(\.\d+)+", v) or version(v) > (2, 19) for v in libc_versions)):
        raise SystemExit(f"Unexpected glibc requirements: {sorted(imported)}")
    if any(s.startswith(("GLIBCXX_", "CXXABI_")) for s in imported):
        raise SystemExit("The binary has a strong C++ runtime dependency")
    needed = set(re.findall(r"\(NEEDED\).*?\[(.+?)\]", dynamic))
    allowed = {"libc.so.6", "libdl.so.2", "libm.so.6", "libpthread.so.0", "librt.so.1",
               "libgcc_s.so.1", "ld-linux.so.3"}
    if needed - allowed or (mode == "static" and needed):
        raise SystemExit(f"Unexpected dependencies or library search paths: {sorted(needed)}")
    symbols = output(reader, "-W", "-s", str(binary))
    if re.search(r"\b(?:IFUNC|GNU_IFUNC)\b", symbols):
        raise SystemExit(f"{binary.name}: unexpected IFUNC symbol")
    if not re.search(r"Description: ARM v7\b|\bTag_CPU_arch:\s*v7\b", attributes):
        raise SystemExit(f"{binary.name}: expected ARMv7 attributes")
    newest = max(libc_versions, key=version) if libc_versions else "none"
    details = (f"ELF32 ARM EABI5 soft-float, flags {flags:#x}\n"
               f"Interpreter {'none' if mode == 'static' else '/lib/ld-linux.so.3'}\n"
               f"Maximum required glibc version {newest}\n"
               f"DT_NEEDED {', '.join(sorted(needed)) or 'none'}\n"
               f"{policy}\n")
    header = output(reader, "-W", "-h", str(binary))
    relocations = output(reader, "-W", "-r", str(binary))
    private = output(objdump, "-p", str(binary)) if objdump else ""
    return f"{details}\n{header}\n{program}\n{dynamic}\n{relocations}\n{attributes}\n{versions}\n{symbols}\n{private}"


def build_record(executable, release, commit, variant):
    if not re.fullmatch(r"[a-f0-9]{40}", commit):
        raise ValueError("Expected a full source commit")
    marker = f"UxPhotos {release} build={variant}:{commit}".encode("ascii")
    if marker not in executable:
        raise ValueError("ELF build variant, version or source commit differs from the requested package")
    digest = hashlib.sha256(executable).hexdigest()
    return f"version={release}\ncommit={commit}\nvariant={variant}\nelf-sha256={digest}\n".encode("ascii")


def reject_private_build_paths(binary):
    # A release ELF must not disclose a Windows user profile or a Unix build user's home.
    if re.search(rb"(?i)(?:[a-z]:[\\/](?:Users|Documents and Settings)[\\/]|/(?:home|Users)/)[^\\/\x00\r\n /]+[\\/]", binary):
        raise ValueError("Production executable contains an absolute user-home path")


def json_bytes(value):
    return (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode()


def tar_gz(entries):
    raw = io.BytesIO()
    with gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0, compresslevel=9) as compressed:
        with tarfile.open(fileobj=compressed, mode="w", format=tarfile.USTAR_FORMAT) as archive:
            dirs = {p.as_posix() for e in entries for p in PurePosixPath(e).parents if p.as_posix() != "."}
            for folder in sorted(dirs):
                directory = tarfile.TarInfo(folder)
                directory.type = tarfile.DIRTYPE
                directory.mode = 0o755
                directory.mtime = EPOCH
                directory.uname = directory.gname = "root"
                archive.addfile(directory)
            for name, (body, mode) in sorted(entries.items()):
                header = tarfile.TarInfo(name)
                header.size = len(body)
                header.mode = mode
                header.mtime = EPOCH
                header.uname = header.gname = "root"
                archive.addfile(header, io.BytesIO(body))
    return raw.getvalue()


def ar(entries):
    out = bytearray(b"!<arch>\n")
    for n, data in entries:
        # appInstallService matches literal member names without GNU ar's slash suffix.
        header = f"{n:<16}{0:<12}{0:<6}{0:<6}{'100644':<8}{len(data):<10}" + chr(96) + "\n"
        out.extend(header.encode("ascii"))
        out.extend(data)
        if len(data) % 2:
            out.extend(b"\n")
    return out


def unpack_ar(package):
    if package[:8] != b"!<arch>\n":
        raise ValueError("Invalid ar header")
    cursor = 8
    while cursor < len(package):
        header = package[cursor:cursor + 60]
        if header[-2:] != b"\x60\n":
            raise ValueError("Invalid member header")
        size = int(header[48:58])
        end = cursor + 60 + size
        if end > len(package):
            raise ValueError("Truncated ar member")
        yield header[:16].decode("ascii").strip(), package[cursor + 60:end]
        cursor = end + size % 2


def validate(package, manifest, commit, *, unlock_dev=False):
    members = dict(unpack_ar(package))
    if list(members) != ["debian-binary", "control.tar.gz", "data.tar.gz"] or members["debian-binary"] != b"2.0\n":
        raise ValueError("Unexpected package container")
    app_id = manifest["id"]
    with tarfile.open(fileobj=io.BytesIO(members["control.tar.gz"]), mode="r:gz") as control:
        data = control.extractfile("control").read().decode()
        if (f"Package: {app_id}\n" not in data or "Architecture: arm\n" not in data
                or f"Version: {manifest['version']}\n" not in data):
            raise ValueError("Missing package identity or ARM architecture")
    with tarfile.open(fileobj=io.BytesIO(members["data.tar.gz"]), mode="r:gz") as actual:
        base = f"usr/palm/applications/{app_id}"
        if manifest["main"] != "uxphotos.bin":
            raise ValueError("Invalid launcher entry point")
        binaries = {"uxphotos.bin": "exec"}
        is_fixture = app_id.endswith(".mediatest") or app_id == "com.github.depius.uxphotos.storagepeer"
        if unlock_dev and (app_id != "com.github.depius.uxphotos" or manifest["title"] != "UxPhotos DEV"):
            raise ValueError("DEV package must keep the original app ID and mark the launcher title")
        variant = "b7-unlock-dev" if unlock_dev else "media-test" if is_fixture else "production"
        shipped = actual.extractfile(f"{base}/uxphotos.bin").read()
        record = build_record(shipped, manifest["version"], commit, variant)
        if actual.extractfile(f"{base}/build-info.txt").read() != record:
            raise ValueError("Packaged build record does not match its executable")
        if unlock_dev:
            binaries.update({("uxphotos" if name == "uxphotos" else f"startup/{name}"): mode
                             for name, mode in PROBES.items()})
        if variant == "production":
            reject_private_build_paths(shipped)
            for entry in actual:
                if entry.isfile() and entry.name.startswith(base + "/"):
                    relative = entry.name.removeprefix(base + "/")
                    if relative.startswith(("startup/", "b7/")) or (
                            relative != "uxphotos.bin" and entry.mode & 0o111):
                        raise ValueError("Production package contains an engineering payload")
        package_info = json.load(actual.extractfile(f"usr/palm/packages/{app_id}/packageinfo.json"))
        if package_info["version"] != manifest["version"] or package_info["id"] != app_id:
            raise ValueError("Package metadata differs from application version or ID")
        storage = f"{app_id}.storage"
        if storage in package_info["services"]:
            service = f"usr/palm/services/{storage}"
            descriptor = json.load(actual.extractfile(f"{service}/services.json"))
            services = descriptor["services"]
            if services == [{"name": storage, "commands": [{"name": "wake", "public": True}]}]:
                binaries["uxphotos-storage-relay"] = "exec"
            elif (app_id == "com.github.depius.uxphotos.mediatest"
                  and package_info["services"] == [storage, f"{app_id}.db8peer"]
                  and services == [{"name": storage, "commands": [{"name": "qualify", "public": True}]}]
                  and f"{base}/uxphotos-storage-relay" not in actual.getnames()):
                peer = f"{app_id}.db8peer"
                peer_descriptor = json.load(actual.extractfile(f"usr/palm/services/{peer}/services.json"))
                if peer_descriptor["services"] != [{"name": peer, "commands": [{"name": "qualify", "public": True}]}]:
                    raise ValueError("Invalid native LS2 peer fixture")
            else:
                raise ValueError("Storage service must expose only its wake command")
        if not is_fixture and (package_info["services"] or
                package_info.get("requiredPermissions") != ["database.operation"] or
                any(name.startswith("usr/palm/services/") or name.endswith("/uxphotos-storage-relay")
                    for name in actual.getnames())):
            raise ValueError("Production must use the named application DB8 permission directly")
        for path, mode in binaries.items():
            member = actual.getmember(f"{base}/{path}")
            if not member.isfile() or member.mode != 0o755:
                raise ValueError(f"{path} is not an executable file")
            Elf(actual.extractfile(member).read()).enforce(mode)
        if json.load(actual.extractfile(f"{base}/appinfo.json")) != manifest:
            raise ValueError("Application metadata differs from manifest")
        if json.load(actual.extractfile(f"usr/palm/packages/{app_id}/packageinfo.json"))["app"] != app_id:
            raise ValueError("Package does not own the declared application")
        if actual.extractfile(f"{base}/icon.png").read(8) != b"\x89PNG\r\n\x1a\n":
            raise ValueError("Missing PNG icon")


def crate_notices(env):
    cargo = shutil.which("cargo", path=env["PATH"])
    metadata = json.loads(output(cargo, "metadata", "--locked", "--format-version", "1", "--offline", env=env))
    rows = ["# Resolved Cargo dependencies", "", "| Crate | License |", "| --- | --- |"]
    entries = {}
    for crate in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
        if crate["name"] == "uxphotos" and crate["source"] is None:
            continue
        name, release = crate["name"], crate["version"]
        license_ = crate["license"] or crate["license_file"] or "UNRESOLVED"
        if "UNRESOLVED" in license_ or re.search(r"\b(?:AGPL|SSPL|BUSL)-", license_):
            raise SystemExit(f"Review required for {name} {release}: {license_}")
        rows.append(f"| {name} {release} | {license_} |")
        directory = Path(crate["manifest_path"]).parent
        explicit = crate["license_file"]
        candidates = [directory / explicit] if explicit else []
        candidates.extend(p for p in directory.iterdir() if p.is_file() and
                          p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT", "UNLICENSE")))
        for p in sorted(set(candidates)):
            if p.is_file():
                entries[f"licenses/crates/{name}-{release}/{p.name}"] = (p.read_bytes(), 0o644)
    supplemental = ROOT / "licenses/crate-supplements"
    for folder in sorted(supplemental.iterdir()):
        if folder.is_dir():
            for notice in sorted(folder.iterdir()):
                if notice.is_file():
                    name = f"licenses/crates/{folder.name}/supplement-{notice.name}"
                    entries[name] = (notice.read_bytes(), 0o644)
    entries["licenses/crate-supplement-inventory.md"] = ((supplemental / "INVENTORY.md").read_bytes(), 0o644)
    entries["licenses/cargo-dependencies.md"] = (("\n".join(rows) + "\n").encode(), 0o644)
    return entries


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--media-test", action="store_true")
    b7 = parser.add_mutually_exclusive_group()
    b7.add_argument("--b7-unlock-dev", action="store_true", help="Package the regular B7 app with the encrypted local vault")
    b7.add_argument("--b7-fixtures", type=Path, help="Add the B7-only synthetic MOV and DB8 service fixtures to Media Test")
    b7.add_argument("--b7-storage-only", action="store_true", help="Package the B7 legacy relay diagnostics without rotation clips")
    b7.add_argument("--b7-native-storage", action="store_true", help="Package the B7 native LS2 and synthetic DB8 qualification")
    b7.add_argument("--b7-native-security", action="store_true", help="Package the B7 follow-up native DB8 owner")
    b7.add_argument("--b7-native-peer", action="store_true", help="Package the independently installed native peer")
    parser.add_argument("--readelf")
    parser.add_argument("--objdump")
    args = parser.parse_args()
    if args.b7_unlock_dev and args.media_test:
        parser.error("--b7-unlock-dev is the regular UxPhotos app, not Media Test")
    if args.binary is None:
        args.binary = (ROOT / "target/b7-unlock-dev" / ARM / "release/uxphotos" if args.b7_unlock_dev else BINARY)
    b7_services = args.b7_fixtures is not None or args.b7_storage_only
    native_owner = args.b7_native_storage or args.b7_native_security
    if (b7_services or native_owner or args.b7_native_peer) and not args.media_test:
        parser.error("B7 diagnostic options require --media-test")
    env = make_env()
    reader = args.readelf or shutil.which("llvm-readelf", path=env["PATH"]) or shutil.which("readelf", path=env["PATH"])
    if not reader:
        parser.error("readelf or llvm-readelf is required")
    if not args.binary.is_file():
        parser.error("build the ARM executable first")
    objdump = args.objdump or shutil.which("llvm-objdump", path=env["PATH"]) or shutil.which("objdump", path=env["PATH"])
    if not objdump:
        parser.error("objdump or llvm-objdump is required")
    inspection = elf(args.binary, reader, objdump=objdump)
    extras = [] if not args.b7_unlock_dev else [
        (name, elf(STARTUP / name, reader, mode, objdump)) for name, mode in PROBES.items()
    ]
    if b7_services:
        relay = "uxphotos-storage-relay"
        extras.append((relay, elf(STARTUP / relay, reader, "exec", objdump)))
    source_commit = ROOT / "SOURCE-COMMIT"
    commit = os.getenv("UXPHOTOS_BUILD_COMMIT") or (
        source_commit.read_text(encoding="ascii").strip() if source_commit.is_file()
        else output("git", "rev-parse", "HEAD", env=env).strip())
    if not (args.b7_unlock_dev or args.media_test or source_commit.is_file()):
        actual_head = output("git", "rev-parse", "HEAD", env=env).strip()
        if commit != actual_head or output("git", "status", "--porcelain", "--untracked-files=normal", env=env).strip():
            raise SystemExit("Package production only from the clean checked-out source commit")
    executable = args.binary.read_bytes()
    if not args.media_test:
        fixtures = [path.name for path in sorted((ROOT / "assets/test").iterdir())
                    if path.is_file() and path.stat().st_size >= 128 and path.read_bytes() in executable]
        if fixtures:
            raise SystemExit(f"Production executable embeds engineering fixtures: {', '.join(fixtures)}")
    elif args.b7_fixtures and b"--acb-rotation-fixture" not in executable:
        raise SystemExit("B7 fixtures require the ARM Media Test build with ACB comparison support")
    elif args.b7_storage_only and b"storage-files" not in executable:
        raise SystemExit("B7 storage diagnostics require the updated ARM Media Test build")
    elif (native_owner or args.b7_native_peer) and b"Native LS2 storage fixture" not in executable:
        raise SystemExit("B7 LS2 diagnostics require the updated ARM Media Test build")
    manifest = json.loads((ASSETS / "appinfo.json").read_text(encoding="utf-8"))
    if args.b7_unlock_dev:
        manifest["title"] = "UxPhotos DEV"
    if args.media_test:
        manifest.update(id=manifest["id"]+".mediatest",title="UxPhotos Media Test",
                        appDescription="Standalone native Starfish diagnostic")
        if args.b7_native_peer:
            manifest.update(id="com.github.depius.uxphotos.storagepeer", title="UxPhotos Storage Peer",
                            appDescription="Independent native peer for synthetic DB8 qualification")
        for key in ("largeIcon", "splashBackground"):
            manifest.pop(key, None)
    app_id, release = manifest["id"], manifest["version"]
    base = f"usr/palm/applications/{app_id}"
    common = [
        ("LICENSE", "LICENSE"), ("THIRD-PARTY-NOTICES.md", "THIRD-PARTY-NOTICES.md"),
        ("assets/fonts/OFL.txt", "licenses/DM-Sans-OFL.txt"),
        ("upstream/plxnative.lock", "licenses/plxnative.lock"),
    ]
    production = [
        ("assets/brand/sidebar/LICENSE", "licenses/Lucide-ISC.txt"),
        *(("assets/fonts/" + name, "licenses/" + name)
          for name in ("UxPhotos-Alphabet-OFL.txt", "UxPhotos-Han-SC-OFL.txt")),
    ]
    dev = [
        ("licenses/musl-COPYRIGHT.txt", "licenses/musl-COPYRIGHT.txt"),
        ("platform/webos/startup-report.sh", "startup/report.sh"),
    ] if args.b7_unlock_dev else []
    app = {"uxphotos.bin": (executable, 0o755)}
    for name in (PROBES if args.b7_unlock_dev else []):
        path = name if name == "uxphotos" else f"startup/{name}"
        app[path] = ((STARTUP / name).read_bytes(), 0o755)
    app["appinfo.json"] = (json_bytes(manifest), 0o644)
    if args.media_test:
        app["icon.png"] = ((ASSETS / "media-test.png").read_bytes(), 0o644)
    else:
        for name in ("icon.png", "largeIcon.png", "splash.png"):
            app[name] = ((ASSETS / name).read_bytes(), 0o644)
    for src, dest in common + ([] if args.media_test else production) + dev:
        app[dest] = ((ROOT / src).read_bytes(), 0o644)
    for src, dest in [
        (".tools/ffmpeg-7.1.6/COPYING.GPLv3", "licenses/FFmpeg-COPYING.GPLv3"),
        (".tools/ffmpeg-build-arm/uxphotos-config.txt", "licenses/FFmpeg-build.txt"),
    ]:
        app[dest] = ((ROOT / src).read_bytes(), 0o644)
    app.update(crate_notices(env))
    variant = "b7-unlock-dev" if args.b7_unlock_dev else "media-test" if args.media_test else "production"
    app["build-info.txt"] = (build_record(executable, release, commit, variant), 0o644)
    if not args.media_test:
        app["resources/sl/SI/appinfo.json"] = (json_bytes({"title": manifest["title"],
            "appDescription": "Odprtokoden odjemalec Synology Photos za lokalno uporabo. Brez telemetrije, analitike, sledenja, oglasov ali samodejnih poročil o zrušitvah."}), 0o644)
    packageinfo = {"app": app_id, "services": [], "requiredPermissions": [], "id": app_id,
                   "loc_name": manifest["title"], "package_format_version": 2,
                   "vendor": manifest["vendor"], "version": release}
    data = {f"{base}/{name}": pair for name, pair in app.items()}
    if not args.media_test:
        packageinfo["requiredPermissions"] = ["database.operation"]
    if b7_services:
        name = f"{app_id}.storage"
        service = f"usr/palm/services/{name}"
        packageinfo["services"].append(name)
        packageinfo["requiredPermissions"] = ["database.operation"]
        data[f"{base}/uxphotos-storage-relay"] = ((STARTUP / "uxphotos-storage-relay").read_bytes(), 0o755)
        data[f"{service}/package.json"] = (json_bytes({"name": name, "main": "start.js", "version": "1.0.0"}), 0o644)
        data[f"{service}/services.json"] = (json_bytes({"id": name, "services": [{"name": name,
            "commands": [{"name": "wake", "public": True}]}]}), 0o644)
        data[f"{service}/start.js"] = ((ROOT / "platform/webos/storage-service.js").read_bytes(), 0o644)
        data[f"{service}/protected-db8.js"] = ((ROOT / "platform/webos/protected-db8.js").read_bytes(), 0o644)
        data[f"{service}/db8-backing.js"] = ((ROOT / "platform/webos/db8-backing.js").read_bytes(), 0o644)
    if b7_services:
        packageinfo["requiredPermissions"] = ["database.operation"]
        fixture_js = (ROOT / "platform/webos/b7-db8-fixture.js").read_bytes()
        for role in ("owner", "peer"):
            name = f"{app_id}.db8{role}"
            packageinfo["services"].append(name)
            service = f"usr/palm/services/{name}"
            data[f"{service}/package.json"] = (json_bytes({"name": name, "main": "start.js", "version": "1.0.0"}), 0o644)
            data[f"{service}/services.json"] = (json_bytes({"id": name, "services": [{"name": name,
                "commands": [{"name": "check", "public": True}]}]}), 0o644)
            data[f"{service}/start.js"] = (b'require("./fixture").start(require("./package.json").name, require("webos-service"));\n', 0o644)
            data[f"{service}/fixture.js"] = (fixture_js, 0o644)
            data[f"{service}/db8-backing.js"] = ((ROOT / "platform/webos/db8-backing.js").read_bytes(), 0o644)
    if args.b7_native_peer:
        packageinfo["requiredPermissions"] = ["database.operation"]
    if native_owner:
        packageinfo["requiredPermissions"] = ["database.operation"]
        fixture_js = (ROOT / "platform/webos/b7-native-storage.js").read_bytes()
        for role in ("storage", "db8peer"):
            name = f"{app_id}.{role}"
            service = f"usr/palm/services/{name}"
            packageinfo["services"].append(name)
            data[f"{service}/package.json"] = (json_bytes({"name": name, "main": "start.js", "version": "1.0.0"}), 0o644)
            data[f"{service}/services.json"] = (json_bytes({"id": name, "services": [{"name": name,
                "commands": [{"name": "qualify", "public": True}]}]}), 0o644)
            data[f"{service}/start.js"] = (fixture_js, 0o644)
            if role == "storage":
                data[f"{service}/protected-db8.js"] = ((ROOT / "platform/webos/protected-db8.js").read_bytes(), 0o644)
    if args.b7_fixtures:
        angles = (0, 90, 180, 270)
        corrected = all((args.b7_fixtures / f"proof-{angle}.mov").is_file() for angle in angles)
        source = "proof" if corrected else "rotation"
        for angle in angles:
            data[f"{base}/b7/orientation-{angle}.mov"] = ((args.b7_fixtures / f"{source}-{angle}.mov").read_bytes(), 0o644)
        if corrected:
            data[f"{base}/b7/presentation-proof"] = (b"Corrected encoded raster and matching display matrices\n", 0o644)
    data[f"usr/palm/packages/{app_id}/packageinfo.json"] = (json_bytes(packageinfo), 0o644)
    kib = (sum(len(body) for body, _ in data.values()) + 1023) // 1024
    control = (f"Package: {app_id}\nVersion: {release}\nArchitecture: arm\nMaintainer: {manifest['vendor']}\n"
               f"Description: {manifest['appDescription']}\nInstalled-Size: {kib}\n"
               "Section: misc\nPriority: optional\nwebOS-Package-Format-Version: 2\nwebOS-Packager-Version: uxphotos-1\n")
    archive = ar([("debian-binary", b"2.0\n"), ("control.tar.gz", tar_gz({"control": (control.encode(), 0o644)})),
                  ("data.tar.gz", tar_gz(data))])
    validate(archive, manifest, commit, unlock_dev=args.b7_unlock_dev)
    dest = (ROOT / ".tools/b7-native-security-package" if args.b7_native_security or args.b7_native_peer else
            ROOT / ".tools/b7-native-storage-package" if args.b7_native_storage else
            ROOT / ".tools/b7-storage-package" if args.b7_storage_only else
            ROOT / ".tools/b7-fixture-package" if args.b7_fixtures else DEST)
    dest.mkdir(parents=True, exist_ok=True)
    name = f"UxPhotos-{release}-B7-UNLOCK-DEV-arm.ipk" if args.b7_unlock_dev else f"{app_id}_{release}_arm.ipk"
    (dest / name).write_bytes(archive)
    digest = hashlib.sha256(archive).hexdigest()
    (dest / f"{name}.sha256").write_text(f"{digest}  {name}\n", encoding="ascii")
    report = "=== uxphotos.bin ===\n" + inspection
    report += "".join(f"\n=== {name} ===\n{details}" for name, details in extras)
    suffix = "b7-unlock-dev-" if args.b7_unlock_dev else "media-test-" if args.media_test else ""
    (dest / f"elf-compatibility-{suffix}{release}.txt").write_text(report, encoding="utf-8")
    print(f"{name}\n{digest}\n{inspection.splitlines()[2]}")


if __name__ == "__main__":
    main()
