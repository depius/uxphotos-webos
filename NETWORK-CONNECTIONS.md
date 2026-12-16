# Network connections

| Destination | Trigger and purpose | Data visible to the destination | Local only |
|---|---|---|---|
| Configured DSM origin | Test connection, sign-in, session checks, browsing, downloads, playback and sign-out | API discovery, relevant authentication fields, selected library requests and media byte ranges | Only the configured private-IP origin |
| Configured private-IP HTTPS DSM origin | Certificate inspection | TLS handshake only, without an HTTP login, cookies or tokens | Only the configured private-IP origin |
| Map tile provider, OpenStreetMap by default | Open or move around Map with Online maps enabled | IP address, map zoom and tile coordinates, cache validators and a generic user agent. No DSM credentials or photo IDs. | New downloads blocked. Fresh cached tiles can still display. |
| Operating-system resolver | Resolve a configured NAS hostname or an enabled map provider | Requested hostname | NAS uses a literal private IP. Online map requests are blocked. |
| Local playback transport | Play selected content through a local media path | Temporary random path and bounded HTTP ranges over IPv4 loopback | Local transport is permitted. Upstream requests still follow the NAS policy. |

The default NAS transport is HTTPS. A manually selected HTTP connection is not encrypted. Certificate review is not an implicit waiver of a changed fingerprint. See [HTTPS setup](docs/NAS-HTTPS.md).

The native TV app does not open a phone sign-in listener. A separate desktop prototype can listen temporarily on a selected LAN interface when explicitly configured for HTTPS pairing. Local only disables this path. It is not the TV sign-in method.

The support QR code is generated locally. Your phone contacts the external support site if you open the link. UxPhotos does not send a donation request. The app does not use a telemetry service, an automatic crash uploader, QuickConnect discovery or a relay.

[Privacy](PRIVACY.md) · [Threat model](THREAT-MODEL.md)
