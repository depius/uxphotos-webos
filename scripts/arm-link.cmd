@echo off
zig cc -target arm-linux-gnueabi.2.19 -mcpu=cortex_a9 %* -no-pie -Wl,--hash-style=both,-z,now "-Wl,-T,%~dp0arm-glibc219.ld"
exit /b %ERRORLEVEL%
