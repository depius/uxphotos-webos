# Threat model for the native TV app

UxPhotos connects directly to a user-selected Synology server. The design assumes a trusted TV, a trusted DSM administrator and a viewer authorized to use the account. It does not make an untrusted, rooted or shared TV safe for a high-value account.

## What the PIN protects

The production vault can hold a reusable DSM password and separately approved certificate records. The PIN derives an encryption key from a random salt. UxPhotos uses PBKDF2-HMAC-SHA256 with 600,000 iterations and ChaCha20-Poly1305 authenticated encryption. The four-digit PIN is not sent to DSM. The design does not rely on an installation-local key, a hardware keystore, DB8 privileges or a hidden adjacent key file.

The PIN is a convenience barrier, not strong protection against theft of the vault. There are 10,000 possible PINs. File access permits offline guessing. The unlocked process must be able to use the password. An attacker who controls that process or the TV can obtain it. A valid older copy of the vault can also replace a newer one. A storage failure can prevent opening the app's saved state.

## Boundaries and remaining exposure

| Boundary | Control | What remains possible |
|---|---|---|
| NAS transport | HTTPS chain and hostname checks, restricted origin and no automatic HTTP fallback | An explicitly configured HTTP connection discloses credentials and content to a network observer. A compromised NAS can serve untrusted data. |
| Local certificate review | Credential-free inspection, independent SHA-256 comparison, exact HTTPS host and port | Verifying a value from the same untrusted connection defeats the independent check. A replacement needs new verification. |
| DSM account | Fresh sign-in after unlocking saved credentials; DSM decides whether it requires a code | A PIN is not DSM 2FA. The app can remain signed in while running. HTTP requires manual submission even when credentials are saved. |
| Shared TV or copied files | Optional credential storage, local access checks and explicit removal | Preferences, account name, NAS address, cached files and the media index are not protected by the PIN vault. Removing files does not guarantee erasure. |
| Network privacy | Local only restricts the configured private-IP origin and blocks tile downloads | Other TV apps and operating-system traffic are outside this policy. Online maps can disclose the approximate viewed area and client IP. |
| Untrusted media | Limits on requests, dimensions and media parsing; local playback uses bounded requests | Malformed files can still stress parsers, codecs or TV memory. The native video helper is not a separate security principal. |
| Project updates | Match the package hash to a trusted record and keep its corresponding source | A checksum obtained from the same compromised location does not establish author identity. |

The native app does not use a phone sign-in listener or a QuickConnect relay. A phone that opens the optional support link contacts the external site itself.

[Security policy](SECURITY.md) · [Network inventory](NETWORK-CONNECTIONS.md) · [Privacy](PRIVACY.md)
