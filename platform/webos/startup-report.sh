# Run with sh (BusyBox-compatible). This report reads firmware state and runs bounded app probes.
exec 2>&1
export LC_ALL=C

app_id=com.github.depius.uxphotos
app=
for root in /media/developer/apps /media/cryptofs/apps ''; do
    candidate="$root/usr/palm/applications/$app_id"
    if test -x "$candidate/uxphotos" && test -x "$candidate/uxphotos.bin"; then
        app="$candidate"
        break
    fi
done
if test -z "$app"; then
    echo 'UxPhotos installation with native launcher and payload was not found.'
    exit 2
fi
cd "$app" || exit 2

echo '=== Host and installation ==='
date
uname -rm
id
pwd
ls -l ./uxphotos ./uxphotos.bin ./startup/probe-c ./startup/probe-c-pie ./startup/probe-rust
cat ./build-info.txt
if test -r /proc/meminfo; then grep -E '^(MemAvailable|MemFree|SwapFree):' /proc/meminfo; fi
if test -r /proc/cpuinfo; then grep -m 1 '^Features' /proc/cpuinfo; fi
for process in $(pidof uxphotos.bin 2>/dev/null); do
    if test -r "/proc/$process/status"; then
        printf '\nUxPhotos process %s\n' "$process"
        grep -E '^(Uid|VmRSS|VmHWM|Threads):' "/proc/$process/status"
    fi
done
for parent in /media/developer /media/internal /media/developer/temp; do
    if test -d "$parent/.$app_id"; then ls -ld "$parent/.$app_id"; fi
done

echo '=== Manual SSH compositor environment ==='
printf 'APPID=%s\nXDG_RUNTIME_DIR=%s\nWAYLAND_DISPLAY=%s\nSDL_VIDEODRIVER=%s\nEGL_PLATFORM=%s\n' \
    "${APPID-}" "${XDG_RUNTIME_DIR-}" "${WAYLAND_DISPLAY-}" "${SDL_VIDEODRIVER-}" "${EGL_PLATFORM-}"
for candidate in /tmp/xdg /run/user/$(id -u); do
    if test -d "$candidate"; then ls -ld "$candidate"; ls -l "$candidate"/wayland-* 2>/dev/null; fi
done
case "${LD_PRELOAD-}" in
    *libSegFault.so*) echo 'SSH LD_PRELOAD includes libSegFault.so' ;;
    ?*) echo 'SSH LD_PRELOAD is set' ;;
    *) echo 'SSH LD_PRELOAD is unset or empty' ;;
esac
if test -r /etc/ld.so.preload; then
    if grep -q 'libSegFault\.so' /etc/ld.so.preload; then
        echo '/etc/ld.so.preload mentions libSegFault.so'
    else
        echo '/etc/ld.so.preload exists and has no libSegFault.so match'
    fi
else
    echo '/etc/ld.so.preload is unavailable'
fi

echo '=== Existing launcher and app logs, before running probes ==='
for file in /tmp/"$app_id"-boot-*/startup.log /tmp/"$app_id"-boot-*/startup.previous.log \
            /tmp/"$app_id"/uxphotos.log /tmp/"$app_id"/uxphotos.log.1 \
            /tmp/"$app_id"/uxphotos.log.2 /tmp/"$app_id"/media.log \
            /tmp/"$app_id"/media.log.1 /tmp/"$app_id"/media.log.2 /tmp/uxphotos-startup.log; do
    if test -f "$file" && test ! -L "$file"; then
        printf '\n--- %s ---\n' "$file"
        tail -n 350 "$file"
    fi
done

echo '=== Last measured app surface and native media stages ==='
for file in /tmp/"$app_id"/uxphotos.log.2 /tmp/"$app_id"/uxphotos.log.1 /tmp/"$app_id"/uxphotos.log \
            /tmp/"$app_id"/media.log.2 /tmp/"$app_id"/media.log.1 /tmp/"$app_id"/media.log; do
    if test -f "$file" && test ! -L "$file"; then
        grep -E 'Display preference|First-frame drawable|framebuffer RGBA|GLES fragment|Original media container|Playback requested version=|Playback worker completed|Firmware video plane rotation|ISO BMFF compatibility|compatibility packets=|Native Load returned|Native Feed result|Callback event|ACB callback|AcbAPI_|getMediaID|isLoadCompleted|LOADCOMPLETED|PLAYING callback|packet accepted|Startup deadline|First decoded|First frame reported|unload confirmed|pipeline|[[]appearance[]]|[[]pairing[]]|[[]discovery[]]|[[]map[]]|[[]mediatest[]]|[[]portrait[]]|[[]collections[]]|[[]software-timing[]]|[[]software-render[]]|[[]software-perf[]]|Software session closed' "$file" | tail -n 100
    fi
done

echo '=== HTTP, demux queue and native Feed measurements ==='
for file in /tmp/"$app_id"/media.log.2 /tmp/"$app_id"/media.log.1 /tmp/"$app_id"/media.log; do
    if test -f "$file" && test ! -L "$file"; then
        printf '\n--- %s ---\n' "$file"
        grep -E '\[(media-perf|software|software-perf|ffmpeg|sdl-audio)\]' "$file" | tail -n 150
    fi
done

echo '=== Persistent UxPhotos startup journal ==='
for parent in /media/developer /media/internal /media/developer/temp; do
    for file in "$parent/.$app_id"/startup-journal.log.1 "$parent/.$app_id"/startup-journal.log; do
        if test -f "$file" && test ! -L "$file"; then
            printf '\n--- %s ---\n' "$file"
            tail -n 100 "$file"
        fi
    done
done
echo '=== Recent relevant kernel events, if readable ==='
if command -v dmesg >/dev/null 2>&1; then
    dmesg 2>/dev/null | grep -Ei 'out of memory|oom-kill|killed process|watchdog|uxphotos' | tail -n 40
fi

echo '=== Firmware media libraries ==='
for info in /etc/webos-release /etc/os-release; do
    if test -r "$info"; then
        grep -E '^(ID|VERSION_ID|WEBOS_RELEASE|WEBOS_VERSION|PLATFORM_RELEASE)=[A-Za-z0-9._"-]+$|^[0-9]+\.[0-9]+(\.[0-9]+)?(-[0-9]+)?$' "$info" | head -n 8
    fi
done
for library in /usr/lib/libplayerAPIs.so.1 /usr/lib/libAcbAPI.so.1 /usr/lib/libstdc++.so.6 /usr/lib/libSDL2-2.0.so.0 /usr/lib/libglib-2.0.so.0 /usr/lib/libgstreamer-1.0.so.0; do
    if test -e "$library"; then ls -l "$library"; fi
done
if command -v readelf >/dev/null 2>&1 && test -r /usr/lib/libplayerAPIs.so.1; then
    readelf --wide --dyn-syms /usr/lib/libplayerAPIs.so.1 2>/dev/null |
        grep -E 'StarfishMediaAPIs(C[12]|D[12]|4LoadEPKcPFvixS1_PvES2_|4Feed|4Play|6Unload|15isLoadCompleted|16notifyForeground|10getMediaID)|_Znwj' | head -n 32
fi
if command -v readelf >/dev/null 2>&1 && test -r /usr/lib/libSDL2-2.0.so.0; then
    readelf --wide --dyn-syms /usr/lib/libSDL2-2.0.so.0 2>/dev/null |
        grep -E 'SDL_webOS(Create|Set|Destroy)ExportedWindow|SDL_Get(DisplayMode|NumDisplayModes|WindowSize|RendererOutputSize)|SDL_SetWindowDisplayMode' | head -n 16
fi

if test "${2-}" = inventory; then
    echo '=== Read-only native media and LG player inventory ==='
    for path in /usr/lib/lib*media*.so* /usr/lib/lib*Acb*.so* /usr/lib/lib*Starfish*.so* \
                /usr/lib/lib*NDL*.so* /usr/lib/lib*lgnc*.so* /usr/lib/lib*EGL*.so* \
                /usr/lib/libplayerAPIs.so.1 /usr/lib/gstreamer-1.0/*; do
        test -f "$path" || continue
        case "$path" in
            */gstreamer-1.0/*demux*|*/gstreamer-1.0/*isomp4*|*/gstreamer-1.0/*sink*|*/gstreamer-1.0/*video*|*/lib*.so*)
                basename "$path"
                if command -v readelf >/dev/null 2>&1; then
                    readelf --wide --dyn-syms "$path" 2>/dev/null |
                        awk '$7 != "UND" {print $8}' |
                        grep -Ei 'rotat|orient|transform|EGLImage|dma.?buf|uMediaClient|setWindow|setMediaId|DisplayWindow' |
                        head -n 25
                fi
                ;;
        esac
    done
    for process in /proc/[0-9]*/comm; do
        grep -Ei 'umediaserver|starfish|photovideo|mediadiscovery|g-media' "$process" 2>/dev/null
    done | sort -u
    for directory in /usr/palm/applications/com.webos.app.photovideo /usr/palm/applications/com.webos.app.mediadiscovery; do
        test ! -d "$directory" || basename "$directory"
    done
fi

echo '=== Recent sanitized NAS certificate stages ==='
for file in /tmp/"$app_id"/uxphotos.log.1 /tmp/"$app_id"/uxphotos.log; do
    if test -f "$file" && test ! -L "$file"; then
        grep -E '\[(tls|connection)\]' "$file" | tail -n 60
    fi
done

loader=/lib/ld-linux.so.3
if test -x "$loader"; then
    echo '=== Loader resolution with the SSH environment ==='
    "$loader" --list "$app/uxphotos.bin"
    echo '=== Loader resolution with an empty per-process LD_PRELOAD ==='
    LD_PRELOAD= "$loader" --list "$app/uxphotos.bin"
fi

echo '=== Minimal staged probes ==='
for probe in probe-c probe-c-pie probe-rust; do
    echo "--- $probe (per-process LD_PRELOAD empty) ---"
    LD_PRELOAD= "./startup/$probe"
    printf 'exit=%s\n' "$?"
done

state="/tmp/$app_id-boot-$(id -u)/diagnostic-state"
log="/tmp/$app_id-boot-$(id -u)/startup.log"
echo '=== Full app headless with inherited SSH preload ==='
./uxphotos --supervise-startup --state-dir "$state" --startup-probe headless
printf 'exit=%s\n' "$?"
if test -f "$log"; then tail -n 85 "$log"; fi

echo '=== Full app headless with an empty per-process LD_PRELOAD ==='
LD_PRELOAD= ./uxphotos --supervise-startup --state-dir "$state" --startup-probe headless
printf 'exit=%s\n' "$?"
if test -f "$log"; then tail -n 85 "$log"; fi

if test "${1-}" = graphics; then
    active=
    for process in $(pidof uxphotos.bin 2>/dev/null); do
        if test "$(readlink "/proc/$process/exe")" = "$app/uxphotos.bin"; then active=1; break; fi
    done
    echo '=== Manual graphics and input probe ==='
    if test -n "$active"; then
        echo 'Skipped because UxPhotos is already active. The existing launcher log above covers that launch.'
    else
        APPID="$app_id" LD_PRELOAD= ./uxphotos --supervise-startup --state-dir "$state" --startup-probe graphics
        printf 'exit=%s\n' "$?"
        if test -f "$log"; then tail -n 100 "$log"; fi
    fi
fi

echo '=== Diagnostic collection complete ==='
