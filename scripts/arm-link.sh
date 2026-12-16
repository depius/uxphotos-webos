#!/bin/sh
exec zig cc -target arm-linux-gnueabi.2.19 -mcpu=cortex_a9 "$@" \
    -no-pie -Wl,--hash-style=both,-z,now "-Wl,-T,$(dirname "$0")/arm-glibc219.ld"
