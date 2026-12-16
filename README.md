<p align="center"><img src="packaging/webos/largeIcon.png" width="104" height="104" alt="UxPhotos logo"></p>
<h1 align="center">UxPhotos</h1>
<p align="center"><strong>Your memories. On the big screen.</strong></p>
<p align="center"><strong>An independent, native Synology Photos client for LG webOS televisions.</strong></p>
<p align="center">Native experience. Beautiful interface. No telemetry.</p>
<p align="center"><kbd>1.0.30 public beta</kbd> <kbd>GPL-3.0-or-later</kbd> <kbd>Rust</kbd> <kbd>LG webOS</kbd> <kbd>13 languages</kbd></p>

[Download](#download) · [Watch demo](#video-demonstration) · [Installation](docs/INSTALL.md) · [User guide](docs/USER-GUIDE.md) · [Compatibility](docs/COMPATIBILITY.md) · [Security](SECURITY.md)

[![UxPhotos Home in Demo Mode, with a featured landscape and recent photos](docs/media/01-home.png)](docs/media/01-home.png)

*Windows simulator · Demo Mode · [Full screenshot gallery](docs/GALLERY.md)*

## About UxPhotos

Bring your Synology Photos library to your television. Rediscover a moment from a previous year, find a familiar face, or put a favourite photo on the big screen. UxPhotos connects directly to your Synology NAS. It does not need an additional media server or a separate UxPhotos account.

## Key features

- **Home & Memories, Timeline, Albums and People:** revisit past moments and browse by date, album or people indexed by Synology Photos.
- **Places & Map:** browse photos with location metadata. Online map tiles are optional.
- **Shared Space and Shared With Me:** see libraries and albums your DSM account can access.
- **Photo Viewer, video, Photo Frame and slideshow:** view photos full-screen, display favourites or play supported recordings.
- **Dark and light themes, Magic Remote navigation:** use the pointer, scroll wheel or directional buttons where supported.
- **Demo Mode:** explore the interface without connecting to a NAS.

**13 interface languages:** English, Slovenian, German, French, Italian, Spanish, Portuguese, Dutch, Polish, Czech, Croatian, Hungarian and Russian.

## Video demonstration

[![Watch the UxPhotos Demo Mode trailer: the Albums screen in the Windows simulator](docs/media/uxphotos-trailer-thumbnail.jpg)](https://github.com/depius/uxphotos-webos/releases/download/v1.0.30/UxPhotos-Demo-Music-Final.mp4)

The trailer shows application navigation and media in the **Windows simulator**, not performance on an LG TV. [Watch with music](https://github.com/depius/uxphotos-webos/releases/download/v1.0.30/UxPhotos-Demo-Music-Final.mp4) | [Watch without sound](https://github.com/depius/uxphotos-webos/releases/download/v1.0.30/UxPhotos-Demo-Silent-Final.mp4) | [Video guide](docs/PRESENTATION.md#video-demonstration)

Map data: [OpenStreetMap contributors](https://www.openstreetmap.org/copyright).

## Selected screenshots

Select an image to open its full-resolution original. The Home view appears above. The [gallery](docs/GALLERY.md) includes all 20 captures; the [user guide](docs/USER-GUIDE.md) shows the PIN, DSM verification code and certificate screens.

<table>
<tr><th>Timeline</th><th>Albums</th></tr>
<tr><td><a href="docs/media/02-timeline.png"><img src="docs/media/02-timeline.png" width="480" alt="Timeline grouped by date"></a></td><td><a href="docs/media/03-albums.png"><img src="docs/media/03-albums.png" width="480" alt="Organised album covers"></a></td></tr>
<tr><th>People</th><th>Places</th></tr>
<tr><td><a href="docs/media/04-people.png"><img src="docs/media/04-people.png" width="480" alt="People with fictional portraits"></a></td><td><a href="docs/media/05-places.png"><img src="docs/media/05-places.png" width="480" alt="Collections grouped by location"></a></td></tr>
<tr><th>Map</th><th>Photo viewer</th></tr>
<tr><td><a href="docs/media/17-map.png"><img src="docs/media/17-map.png" width="480" alt="OpenStreetMap with demo photo locations"></a><br>© <a href="https://www.openstreetmap.org/copyright">OpenStreetMap contributors</a></td><td><a href="docs/media/08-landscape-viewer.png"><img src="docs/media/08-landscape-viewer.png" width="480" alt="Landscape photo in the full-screen viewer"></a></td></tr>
<tr><th>Video player</th><th>Photo Frame</th></tr>
<tr><td><a href="docs/media/10-video-player.png"><img src="docs/media/10-video-player.png" width="480" alt="Sample clip in the video player"></a></td><td><a href="docs/media/11-photo-frame.png"><img src="docs/media/11-photo-frame.png" width="480" alt="Demo Mode Photo Frame"></a></td></tr>
<tr><th>Dark theme</th><th>Light theme</th></tr>
<tr><td><a href="docs/media/12-dark-theme.png"><img src="docs/media/12-dark-theme.png" width="480" alt="Dark appearance"></a></td><td><a href="docs/media/13-light-theme.png"><img src="docs/media/13-light-theme.png" width="480" alt="Light appearance"></a></td></tr>
</table>

## Built for webOS

UxPhotos is a native Rust application, not a browser-based app. It uses SDL2 and OpenGL ES for hardware-accelerated rendering and integrates with native webOS media APIs. Video playback depends on the device, firmware, codec and recording.

## Download

**[UxPhotos 1.0.30: First Public Beta](https://github.com/depius/uxphotos-webos/releases/tag/v1.0.30)**

[Download ARM IPK](https://github.com/depius/uxphotos-webos/releases/download/v1.0.30/com.github.depius.uxphotos_1.0.30_arm.ipk) | [SHA-256 checksums](https://github.com/depius/uxphotos-webos/releases/download/v1.0.30/SHA256SUMS.txt) | [Corresponding source](https://github.com/depius/uxphotos-webos/releases/download/v1.0.30/uxphotos-source-613767d5f860.tar.gz) | [Build instructions](#building-from-source)

Check the full IPK digest before installation. See [build provenance](docs/PROVENANCE.md).

## Requirements

- A compatible LG webOS television and a suitable homebrew installation method.
- For a personal library: a Synology NAS with Synology Photos, a DSM account with access and a network path from the television to the NAS.
- A NAS or account is not needed for **Explore demo**. Use **HTTPS** for real sign-ins.

## Compatibility

The reference television is the **LG OLED B7 (2017), webOS 3.9**. Earlier builds ran on that model; this exact beta package has not completed physical TV validation. Static import checks on earlier packages across 11 webOS firmware samples (3.4.0–11.2.0) do not establish support on those televisions. Using a newer TV? [Share a compatibility report](https://github.com/depius/uxphotos-webos/issues/new/choose). See the [compatibility matrix](docs/COMPATIBILITY.md) for exact evidence and limits.

## Installation

1. Check the [compatibility notes](docs/COMPATIBILITY.md) and obtain a trusted copy of the native ARM IPK.
2. Connect the computer and the TV to the same network. Use [webOS Dev Manager](https://github.com/webosbrew/dev-manager-desktop) through an eligible Developer Mode setup or an existing compatible homebrew configuration.
3. Compare the SHA-256 of `com.github.depius.uxphotos_1.0.30_arm.ipk` with the exact build record. Stop if it does not match.
4. Install the IPK. Open **UxPhotos**. Select **Explore demo** or **Connect to Synology**.

See the [installation and upgrade guide](docs/INSTALL.md). Developer Mode can expire. UxPhotos is not an LG Content Store listing.

## Authentication

Enter your NAS details and sign in with a DSM account that has access to Synology Photos. Use a dedicated non-administrator account with access only to the collections you need.

**Remember Me** is optional. When you use saved credentials, enter your **four-digit local PIN at each fresh application launch**. It unlocks the encrypted local vault. It does not replace your DSM password or a DSM verification code. Anyone who copies the vault can test all PIN combinations offline; leave **Remember Me** off on shared or untrusted TVs.

Saved HTTPS credentials can initiate sign-in after the PIN unlock. If DSM requests a supported one-time code, enter a fresh code. UxPhotos does not independently require or bypass DSM 2FA, and does not persist DSM sessions, OTPs or trusted-device identifiers between processes. Saved HTTP credentials still require an explicit **Sign in**.

HTTPS verifies the certificate chain and hostname by default. For an eligible private-IP exception, [verify the full certificate fingerprint independently](docs/NAS-HTTPS.md); a changed certificate is not silently trusted. HTTP is not an automatic fallback and exposes credentials, codes, sessions and media in transit.

[Connection and sign-in guide](docs/USER-GUIDE.md) · [Security policy and PIN limitations](SECURITY.md)

## Privacy and security

No telemetry, analytics, ads, automatic crash uploads or developer-operated cloud service. The app talks to your configured Synology services. If you enable online maps, the tile provider sees your IP address and requested map tiles, not your DSM credentials or photo identifiers. Local settings and cached library data can remain on the device.

[Privacy](PRIVACY.md) · [Network connections](NETWORK-CONNECTIONS.md) · [Security reporting](SECURITY.md#report-a-security-issue) · [Threat model](THREAT-MODEL.md)

## Known limitations

Native video and audio depend on the device, firmware and file format. A 4K panel does not guarantee a 4K photo surface. People, Places and Map depend on available metadata and indexing. QuickConnect relay, phone sign-in on TV and Secure SignIn approval notifications are not supported. See [known issues and workarounds](KNOWN-ISSUES.md).

## Building from source

Prepare the Windows toolchain and dependencies with the [developer guide](docs/DEVELOPER-GUIDE.md). In a prepared checkout, run:

```powershell
python scripts/build.py check --offline
python scripts/build.py arm --offline
python scripts/package.py
```

Keep each package, its checksum and the complete corresponding source together.

## Developer and support

Developed by **Matej Skuhala (depius)**. [Contribute or report an ordinary problem](CONTRIBUTING.md). Use the [security policy](SECURITY.md) for private vulnerability reporting.

UxPhotos is free and open source. If you enjoy it, you can [buy me a coffee](https://buymeacoffee.com/depius). Support is appreciated and never required.

## License and acknowledgements

UxPhotos source is licensed under [GPL-3.0-or-later](LICENSE). Thanks to webOSbrew, Plyn (formerly PlxNative), UxAir and the maintainers of the libraries, fonts and map data used by the project. See the [third-party notices](THIRD-PARTY-NOTICES.md) and the [Demo Mode asset inventory](assets/demo/README.md).

UxPhotos is independent and is not affiliated with, endorsed by or sponsored by Synology or LG Electronics. Synology, Synology Photos, LG and webOS are trademarks of their respective owners.
