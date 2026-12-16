# LG webOS compatibility

**What is known:** previous UxPhotos builds ran on an LG OLED B7. The firmware inventories below show a plausible native path through webOS 11.2.0. They are **not a list of supported TVs**. A model year does not identify the installed operating system. Match the platform version, build and package digest.

## What has run

| Evidence | Observed result | Limits |
|---|---|---|
| Physical LG OLED B7, webOS 3.9.0 | Earlier UxPhotos builds displayed the library, handled the Magic Remote and played selected recordings. The owner reported 1.0.28 DEV working. | Does not validate this candidate, a non-root installation or a different TV. Earlier media results were file-specific. |
| Windows simulator | Application UI, Demo Mode and synthetic account or certificate screens | Does not use LG's graphics, storage, remote or decoder. |
| Packaged ARM/QEMU guest, 1.0.30 baseline identified below | Headless startup exited normally. Both Welcome and an inaccessible-vault screen rendered. No IP connection was observed in those two graphical fixtures. | The guest did not exercise a physical TV, a successful vault unlock or an actual DSM login. |
| LG webOS TV Simulator | [LG supports web apps only](https://webostv.developer.lge.com/develop/tools/simulator-introduction#limitations). | It cannot run this native IPK. It is not the Windows build of UxPhotos. |

## Static firmware matrix

This single table supersedes the older per-version matrices. The three historical packages below matched every strong versioned import of **uxphotos.bin** across their required library dependency trees in each row. The last column is a source-level comparison of runtime lookup names, not an observed video session.

| Platform | Firmware sample | Missing strong imports, A / B / C | Candidate Starfish video path |
|---|---|---|---|
| 3.4.0 | 05.60.30.01 | 0 / 0 / 0 | COW Feed, ACB; SDL audio callback fallback |
| 3.9.2 | 06.19.80.01 | 0 / 0 / 0 | COW Feed, ACB |
| 4.4.2 | 05.50.15.01 | 0 / 0 / 0 | C++11 Feed, ACB |
| 4.10.0 | 05.40.20.01 | 0 / 0 / 0 | C++11 Feed, ACB |
| 5.3.1 | 04.30.90.01 | 0 / 0 / 0 | C++11 Feed, SDL exported window |
| 6.4.0 | 03.40.82.01 | 0 / 0 / 0 | C++11 Feed, SDL exported window |
| 7.4.0 (TV 22) | 04.40.90.01 | 0 / 0 / 0 | C++11 Feed, SDL exported window |
| 8.3.0 (TV 23) | 03.30.60.01 | 0 / 0 / 0 | C++11 Feed, SDL exported window |
| 9.2.0 (TV 24) | 23.20.50.01 | 0 / 0 / 0 | C++11 Feed, SDL exported window |
| 10.2.0 (TV 25) | 33.20.40.01 | 0 / 0 / 0 | C++11 Feed, SDL exported window |
| 11.2.0 (TV 26) | 43.21.70.01 | 0 / 0 / 0 | C++11 Feed, SDL exported window |

**Package identities, not download checksums.** Each result applies to the listed SHA-256 only. A later build can have the same version but a different binary. Use its accompanying verification record, not these values, to verify a new package.

- **A: 1.0.26 production candidate**, 223 strong imports. `4d0d2d27725cada7450b4ff7e0a886295346ab3b46e70ec7153ef1d392aaa41c`
- **B: 1.0.29 DEV**, 224 strong imports. `125e379f2f8759704562f399409b6794d1bde023139a7c9986cb707b99d21aea`
- **C: 1.0.30 pre-presentation baseline**, 224 strong imports. `207719a9d714ae4ef498635ec7f83b16cefa5094e29cfe3fbeccf5de4f1aee26`

The [webOSbrew inventory](https://github.com/webosbrew/dev-toolbox-cli/releases/tag/v20260731-e1bb0c0) is the data set [pinned by Płyń](https://github.com/plyn-tv/plyn/blob/main/ci/dependencies.json). Archive SHA-256: `639721a0c2248b13e5984930b53729cc201f022725954086aca35e2ccae515b5`. The sample set does not include 3.9.0 or 10.3.1. No conclusion extends to every minor release between samples.

### What the checks mean

- **Loader:** ARMv7 EABI5 soft-float, `/lib/ld-linux.so.3`, libc, libpthread, libm and libdl. Some pthread and dl names moved to libc. The check matches exact versioned names across the dependency closure, not necessarily in their original library. The highest strong version was GLIBC_2.17. GLIBC_2.18 was associated with a weak reference. Unavailable weak names were counted separately.
- **Graphics and remote:** all 40 required SDL entry points were listed. This does not establish a working Wayland surface, transparent overlay, native 4K UI, focus, pointer, Back button or suspend/resume. [Hardware details](../HARDWARE.md)
- **Media:** the 3.x and 4.x samples expose nine ACB calls. The 5.x and later samples instead expose three SDL window export calls. The isolated UxPhotos helper must create and position a usable exported window, receive decoder output and close cleanly. The symbol check does not exercise those steps or establish audio sync.
- **Storage:** all ten core LS2 symbols were listed. An optional public registration symbol was absent on 11.2.0. Neither result proves service authorization, writable storage or persistence across a restart. The production PIN vault does not depend on a DB8 credential grant.

## Why Płyń and UxAir are references only

[Płyń's early 5+ port](https://github.com/plyn-tv/plyn/blob/main/docs/webos5-port.md) reached the library before video worked. Later [6.5.2 hardware results](https://github.com/plyn-tv/plyn/issues/22) and the [10.3.1 lab report](https://github.com/plyn-tv/plyn/blob/main/docs/webos10-lab-report.md) demonstrate playback through its exported-window path. [Other Płyń reports](https://github.com/plyn-tv/plyn/blob/main/docs/compatibility.md) cover additional models. These do not test the UxPhotos helper's process or window context. The [UxAir C4 report](https://github.com/depius/uxair-webos/pull/10#issuecomment-7448050525) used NDL, not the UxPhotos Starfish route.

[Known limitations](../KNOWN-ISSUES.md) · [Installation](INSTALL.md) · [Build and verification](DEVELOPER-GUIDE.md)
