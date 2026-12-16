# Privacy in UxPhotos

UxPhotos has no telemetry, analytics, tracking, advertising or automatic crash uploads. It does not run a cloud relay. It uses the Synology Photos server you configure.

## What the TV can keep

- **Settings:** NAS address, account name and viewing preferences. These are not inside the credential vault.
- **Library data:** an account-scoped SQLite index, thumbnails, map tiles and other cached images. Metadata can include filenames, album and People information, capture dates and locations. A local PIN is not a lock for these files.
- **Optional encrypted vault:** a reusable DSM password for the exact connection and account, and any separately approved certificate trust. The app does not save OTPs, trusted-device identifiers or DSM sessions across starts. A copied four-digit PIN vault can be guessed offline. [Saved logins and 2FA](SECURITY.md#saved-logins-and-2fa)
- **Local diagnostics:** bounded logs with optional detailed logging. Review every export. Omit credentials, local network details, filenames, screenshots of real accounts and personal media from reports.

## Where data goes

The app requests your authorized photos, albums, recordings and related metadata from DSM. HTTPS is recommended. HTTP exposes credentials, verification codes, tokens and media in transit. [Reviewing a certificate](docs/NAS-HTTPS.md) uses a TLS handshake without sending a login.

**Online maps** requests tiles for the area you view. The tile service sees your IP address and the requested map area. The request does not include your DSM credentials, photo IDs or separate latitude and longitude fields. Tile coordinates can still identify a small area.

**Local only** requires a reachable private IPv4 or unique-local IPv6 address. It limits UxPhotos to the configured NAS origin and blocks online tile downloads. It does not restrict the rest of the TV. To change to another NAS address, turn off Local only first.

QuickConnect discovery and relay are not used. If you scan and open the support link, your phone contacts the external site. See [Network connections](NETWORK-CONNECTIONS.md).

## Remove data

- Turn off **Online maps** to stop new downloads. Cached tiles and the bundled world map can remain visible.
- Select **Clear local cache** to remove cached media images, map tiles and the library index. The app can rebuild them later. This does not sign you out.
- Turn off **Remember Me** or select **Sign out** to request deletion of the saved login. If deletion is pending, select **Retry removal**.
- Review or remove a saved certificate separately under **Trusted NAS certificate**. Do not assume deleting a login deletes the certificate.

Removal is not guaranteed secure erasure. Keep independent access to DSM if you need to revoke access remotely.
