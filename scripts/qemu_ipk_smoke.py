#!/usr/bin/env python3
"""Boot the exact packaged ELF under ARM/QEMU, without a TV or any network."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile

from build import ROOT
from package import build_record, unpack_ar, validate
from qemu_startup import LIBC_SHA256, initramfs


def main():
    parser = argparse.ArgumentParser()
    for name in ("ipk", "qemu", "kernel", "libc-deb", "busybox", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--b7-unlock-dev", action="store_true")
    args = parser.parse_args()
    body = args.ipk.read_bytes()
    app_id = "com.github.depius.uxphotos"
    base = "usr/palm/applications/" + app_id
    data = dict(unpack_ar(body))["data.tar.gz"]
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        manifest = json.load(archive.extractfile(base + "/appinfo.json"))
        binary = archive.extractfile(base + "/uxphotos.bin").read()
    if manifest["id"] != app_id:
        raise SystemExit("Expected the normal UxPhotos production ID")
    validate(body, manifest, args.commit, unlock_dev=args.b7_unlock_dev)
    record = build_record(binary, manifest["version"], args.commit, "b7-unlock-dev" if args.b7_unlock_dev else "production")
    libc = args.libc_deb.read_bytes()
    if hashlib.sha256(libc).hexdigest() != LIBC_SHA256:
        raise SystemExit("Expected the pinned ARM glibc 2.19 guest")
    with tempfile.TemporaryDirectory(prefix="ipk-smoke-", dir=ROOT / ".tools") as folder:
        stage = Path(folder)
        image = stage / "uxphotos.bin"
        image.write_bytes(binary)
        init = stage / "init"
        init.write_bytes(b"""#!/app/busybox sh
/app/busybox mount -t proc proc /proc
/app/uxphotos.bin --startup-probe headless
status=$?
echo "PACKAGED-HEADLESS-EXIT=$status"
/app/busybox poweroff -f
""")
        ramdisk = stage / "initramfs.cpio.gz"
        ramdisk.write_bytes(initramfs(libc, init, None,
                                      {"app/uxphotos.bin": image, "app/busybox": args.busybox},
                                      include_startup_probes=False))
        command = [str(args.qemu), "-M", "virt", "-cpu", "cortex-a15", "-m", "512", "-nic", "none",
                   "-display", "none", "-monitor", "none", "-serial", "stdio", "-no-reboot",
                   "-kernel", str(args.kernel.resolve()), "-initrd", str(ramdisk.resolve()),
                   "-append", "console=ttyAMA0 rdinit=/init quiet panic=1"]
        with args.output.open("wb") as log:
            log.write(record)
            log.flush()
            subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, timeout=120, check=True)
    if b"PACKAGED-HEADLESS-EXIT=0" not in args.output.read_bytes():
        raise SystemExit("The packaged production entry did not exit cleanly in the ARM guest")
    print(record.decode().strip(), "\nPASS: packaged ARM/glibc 2.19 headless startup; no network")


if __name__ == "__main__":
    main()
