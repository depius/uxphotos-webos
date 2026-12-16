$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$Tools = Join-Path $Root '.tools'
New-Item -ItemType Directory -Force $Tools | Out-Null

function Receive-VerifiedFile($Url, $Filename, $Sha256) {
    $Path = Join-Path $Tools $Filename
    if (!(Test-Path -LiteralPath $Path)) {
        & curl.exe --fail --silent --show-error --location --retry 2 $Url -o $Path
        if ($LASTEXITCODE -ne 0) { throw "Download failed for $Filename" }
    }
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Sha256) {
        throw "Checksum mismatch for $Path. Remove the invalid download and retry."
    }
    return $Path
}

function Expand-PinnedArchive($File, $Destination) {
    New-Item -ItemType Directory -Force $Destination | Out-Null
    & tar.exe -xf $File -C $Destination
    if ($LASTEXITCODE -ne 0) { throw "Extraction failed for $File" }
}

$Rustup = Receive-VerifiedFile 'https://static.rust-lang.org/rustup/archive/1.29.3/x86_64-pc-windows-gnu/rustup-init.exe' 'rustup-init.exe' 'F6289656CE42E1099F3CBC6F10EF6321DFDE54773FAF599DD36FD3B1F07D9103'
$env:CARGO_HOME = Join-Path $Tools 'cargo'
$env:RUSTUP_HOME = Join-Path $Tools 'rustup'
& $Rustup -y --no-modify-path --profile minimal --default-host x86_64-pc-windows-gnu --default-toolchain 1.89.0 -c rustfmt -c clippy -t armv7-unknown-linux-gnueabi
if ($LASTEXITCODE -ne 0) { throw 'Rust installation failed' }

$Mingw = Receive-VerifiedFile 'https://github.com/mstorsjo/llvm-mingw/releases/download/20251202/llvm-mingw-20251202-msvcrt-x86_64.zip' 'mingw.zip' 'A2661B099B8870726EA7E10D7A2A7A6A8F700A6FA4D6BD0CBAAB4DF6AFE98BF3'
if (!(Test-Path (Join-Path $Tools 'llvm-mingw-20251202-msvcrt-x86_64/bin/llvm-readelf.exe'))) {
    Expand-PinnedArchive $Mingw $Tools
}
$Zig = Receive-VerifiedFile 'https://ziglang.org/download/0.14.1/zig-x86_64-windows-0.14.1.zip' 'zig.zip' '554F5378228923FFD558EAC35E21AF020C73789D87AFEABF4BFD16F2E6FEED2C'
if (!(Test-Path (Join-Path $Tools 'zig-x86_64-windows-0.14.1/zig.exe'))) {
    Expand-PinnedArchive $Zig $Tools
}
$Sdl = Receive-VerifiedFile 'https://github.com/libsdl-org/SDL/releases/download/release-2.32.10/SDL2-2.32.10-win32-x64.zip' 'sdl.zip' '6CF9706EEFD0A4A06DC764007934D428AFAF029FABDD408A9E646048C91E18FB'
$SdlDir = Join-Path $Tools 'sdl'
if (!(Test-Path (Join-Path $SdlDir 'SDL2.dll'))) {
    Expand-PinnedArchive $Sdl $SdlDir
}
$Ffmpeg = Receive-VerifiedFile 'https://ffmpeg.org/releases/ffmpeg-7.1.6.tar.xz' 'ffmpeg-7.1.6.tar.xz' 'D1406DEA139DBA8B99409D78222272FE25FE30CC5DAD7E11C70874F45E4ED17F'
$Make = Receive-VerifiedFile 'https://mirror.msys2.org/msys/x86_64/make-4.4.1-3-x86_64.pkg.tar.zst' 'make-msys-4.4.1.tar.zst' 'AF0BDBA17F06FE037F0194069ADAA31A8FE45F1A11381501896AEA1FAE37BD5D'
$MakeDir = Join-Path $Tools 'make-msys'
if (!(Test-Path (Join-Path $MakeDir 'usr/bin/make.exe'))) {
    Expand-PinnedArchive $Make $MakeDir
}
Write-Output 'Workspace toolchain ready. Run python scripts/build.py desktop or python scripts/build.py arm.'
