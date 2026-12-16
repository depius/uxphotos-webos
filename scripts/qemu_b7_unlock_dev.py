"""Offline packaged B7 vault native entry: fresh Welcome vs inaccessible vault.

Only tests UI control flow under an SDL ABI fixture, not B7 storage or pixels.
"""
import argparse
import hashlib
import io
import json
import re
from pathlib import Path
import subprocess
import tarfile
import tempfile
import tomllib

import qemu_startup
from package import build_record, unpack_ar, validate

ROOT = Path(__file__).resolve().parents[1]
APP = "com.github.depius.uxphotos"
SDL = r'''
#define SDL_WaitEventTimeout original_Wait
#define SDL_RenderPresent original_Present
#include "qemu-video-sdl.c"
#undef SDL_WaitEventTimeout
#undef SDL_RenderPresent
#include <sys/socket.h>
#include <sys/syscall.h>
#include <errno.h>
/* An application libc connect on IP is a test failure even with -nic none.
   Local Unix-domain calls use the normal kernel operation. */
int connect(int fd,const struct sockaddr *addr,socklen_t len) {
    if (addr && len>=sizeof(addr->sa_family) &&
        (addr->sa_family==AF_INET || addr->sa_family==AF_INET6)) {
        static const char s[]="FIXTURE-IP-CONNECT\n"; write(2,s,sizeof(s)-1);
        errno=ENETUNREACH; return -1;
    }
    return syscall(SYS_connect,fd,addr,len);
}
void SDL_RenderPresent(void *r) {
    static int presented;
    if (!presented++) { static const char s[]="FIXTURE-PRESENT\n"; write(2,s,sizeof(s)-1); }
    original_Present(r);
}
int SDL_WaitEventTimeout(int *e,int timeout) {
    static int n;
    memset(e,0,56);
    if (++n>=80) { e[0]=0x100; return 1; } /* platform quit only */
    usleep(30000); return 0;
}
'''
LAUNCH = r'''
#include <unistd.h>
#include <stdlib.h>
#include <grp.h>
int main(int argc,char **argv) {
    if(argc!=2 || setgroups(0,0) || setgid(1000) || setuid(1000) || geteuid()!=1000) return 3;
    if(setenv("LD_PRELOAD","/lib/libSDL2-2.0.so.0",1)) return 4;
    execl(argv[1],argv[1],(char*)0); return 5;
}
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("ipk", "qemu", "kernel", "libc-deb", "busybox", "zig", "output"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--probe-root", type=Path, help=argparse.SUPPRESS)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--production", action="store_true", help="Check the production vault package")
    a = parser.parse_args()
    libc = a.libc_deb.read_bytes()
    if hashlib.sha256(libc).hexdigest() != qemu_startup.LIBC_SHA256:
        raise ValueError("Pinned ARM glibc 2.19 required")
    ipk = a.ipk.read_bytes()
    data = dict(unpack_ar(ipk))["data.tar.gz"]
    base = "usr/palm/applications/"+APP
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        manifest = json.load(archive.extractfile(base+"/appinfo.json"))
        binary = archive.extractfile(base+"/uxphotos.bin").read()
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    if (manifest["id"], manifest["main"], manifest["version"]) != (APP, "uxphotos.bin", version):
        raise ValueError("Wrong app/entry/version")
    variant = "production" if a.production else "b7-unlock-dev"
    validate(ipk, manifest, a.commit, unlock_dev=not a.production)
    record = build_record(binary, version, a.commit, variant).decode().strip()
    with tempfile.TemporaryDirectory(prefix="uxphotos-unlock-arm-") as tmp:
        t = Path(tmp)
        (t/"sdl.c").write_text(SDL, encoding="ascii")
        (t/"launch.c").write_text(LAUNCH, encoding="ascii")
        (t/"uxphotos.bin").write_bytes(binary)
        (t/"app.tgz").write_bytes(data)
        subprocess.run([str(a.zig.resolve()), "cc", "-target", "arm-linux-gnueabi.2.19", "-mcpu=cortex_a9",
                        "-shared","-fPIC","-Wl,--hash-style=both,-z,now","-Wl,-T,"+str(ROOT/"scripts/arm-glibc219.ld"),
                        "-O2","-I",str(ROOT/"platform/webos"),str(t/"sdl.c"),"-o",str(t/"sdl.so")],check=True)
        subprocess.run([str(a.zig.resolve()),"cc","-target","arm-linux-musleabi","-static","-O2",
                        str(t/"launch.c"),"-o",str(t/"launch")],check=True)
        for case, route in (("fresh","Welcome"),("inaccessible","EncryptedVaultLocked")):
            init = t/"init"
            init.write_text(f"""#!/app/busybox sh
BB=/app/busybox
$BB mount -t proc proc /proc
$BB chmod 1777 /tmp
$BB mkdir -p /usr/lib
$BB cp /fixtures/sdl.so /lib/libSDL2-2.0.so.0
$BB ln -s /lib/libSDL2-2.0.so.0 /usr/lib/libSDL2-2.0.so.0
cd / && $BB tar xzf /fixtures/app.tgz
cd /{base} || exit 3
if test '{case}' = inaccessible; then
    root=/media/developer/.{APP}
    $BB mkdir -p "$root"
    echo '{{"encrypted_vault_expected":true}}' >"$root/settings.json"
    echo 'INVALID-SYNTHETIC-V1' >"$root/uxphotos-encrypted-vault-v1.dat"
    $BB chown -R 1000:1000 "$root"
    $BB chmod 700 "$root" && $BB chmod 777 "$root" && echo FIXTURE-RESET-MODE
fi
/fixtures/launch /{base}/uxphotos.bin
echo "FIXTURE-EXIT=$?"
$BB grep 'Startup route=' /tmp/{APP}/uxphotos.log
if test '{case}' = inaccessible; then
    test "$($BB cat "$root/uxphotos-encrypted-vault-v1.dat")" = INVALID-SYNTHETIC-V1 && echo FIXTURE-LEAF-UNCHANGED
fi
$BB poweroff -f
""", encoding="ascii", newline="\n")
            files = {"app/busybox":a.busybox,"app/uxphotos.bin":t/"uxphotos.bin",
                     **{"fixtures/"+name:t/name for name in ("sdl.so","launch","app.tgz")}}
            ram = t/"guest.gz"
            ram.write_bytes(qemu_startup.initramfs(libc,init,None,files,include_startup_probes=False))
            result = subprocess.run([str(a.qemu.resolve()),"-M","virt","-cpu","cortex-a15","-m","512","-nic","none",
                                     "-display","none","-monitor","none","-serial","stdio","-no-reboot",
                                     "-kernel",str(a.kernel.resolve()),"-initrd",str(ram),
                                     "-append","console=ttyAMA0 rdinit=/init quiet panic=1"],
                                    stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=120,check=True)
            out = result.stdout.decode("ascii",errors="replace")
            routes = re.findall(r"Startup route=(\w+)",out)
            required=["FIXTURE-PRESENT","[BOOT] First frame presented","FIXTURE-EXIT=0"]
            if case=="inaccessible":
                required.extend(["FIXTURE-RESET-MODE","FIXTURE-LEAF-UNCHANGED"])
            missing=[m for m in required if m not in out]
            if missing or not routes or set(routes)!={route} or "FIXTURE-IP-CONNECT" in out:
                raise RuntimeError(f"{case}: missing={missing}; observed startup routes={routes}; "
                                   f"IP connect attempted={'FIXTURE-IP-CONNECT' in out}; guest output:\n{out[-5000:]}")
            record += f"\nPASS {case}: {route}, full UI frame, no IP connect observed, exit 0"
    record+="\nQEMU only: volatile guest root, simulated inaccessible leaf; no TV, DSM or successful unlock.\n"
    a.output.write_text(record,encoding="utf-8")
    print(record)


if __name__=="__main__":
    main()
