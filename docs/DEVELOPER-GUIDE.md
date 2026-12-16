# Build and verify UxPhotos

Run these commands in PowerShell from the project root. Use a short local path, Git for Windows with Bash, Python 3.12 or later, `curl.exe` and `tar.exe`. Start from a clean Git checkout for a production package. Do not mix the Git checkout and a separately extracted source archive.

## Prepare a Windows workspace

The setup script needs internet access. It prepares the project-local Rust toolchain, ARM target, LLVM-MinGW, Zig, desktop SDL2, FFmpeg sources and Make. Review the [pinned setup script](../scripts/setup-windows.ps1) before running it.

```powershell
powershell.exe -NoProfile -File scripts/setup-windows.ps1
```

For a **Git checkout**, fetch the locked Cargo dependencies before using offline mode:

```powershell
$env:CARGO_HOME = (Resolve-Path .tools/cargo).Path
$env:RUSTUP_HOME = (Resolve-Path .tools/rustup).Path
.\.tools\cargo\bin\cargo.exe fetch --locked
```

For a **complete corresponding-source archive**, use its supplied Cargo registry, Cargo configuration and `SOURCE-COMMIT`. Skip the Cargo fetch. The archive is not a preinstalled toolchain. The offline flags below assume all required tools and sources are already available.

## Test and explore

```powershell
python scripts/build.py check --offline
python scripts/build.py desktop --offline
.\target\release\uxphotos.exe --demo
```

Stop if a command fails. Use a new synthetic state directory for test captures. The Windows application simulates the UI, not the retail firmware or LG video driver. [Presentation guide](PRESENTATION.md)

## Build the native package

From the same source revision, run:

```powershell
python scripts/test_release_identity.py
python scripts/test_legacy_elf.py
python scripts/build.py arm --offline
python scripts/package.py
Get-FileHash .\dist\com.github.depius.uxphotos_1.0.30_arm.ipk -Algorithm SHA256
```

The native target is ARMv7 EABI5 soft-float with a glibc 2.19 linker policy. The production variant includes the PIN vault and excludes startup probes. Do not use the DEV, Media Test or engineering variant as the normal release. [Installation](INSTALL.md)

## Bundle and verify corresponding source

Use a **clean, committed Git checkout**. Generate the source archive from the same commit as the IPK. Rebuild that archive in a fresh directory with the prepared toolchain:

```powershell
python scripts/source_bundle.py
$commit = git rev-parse HEAD
$archive = "dist/uxphotos-source-$($commit.Substring(0,12)).tar.gz"
python scripts/rebuild_vendored.py $archive --commit $commit
```

Check the rebuilt package digest against the first build. Investigate any difference before distribution. Keep the exact IPK, checksum, revision, full source archive, [notices](../THIRD-PARTY-NOTICES.md) and verification record together. Never substitute evidence from another build with the same version number.

Separate the [compatibility evidence](COMPATIBILITY.md) into desktop behavior, ARM guest checks, firmware symbol checks and physical observations. Do not publish tokens, real account data, private device paths or personal media in a verification record.
