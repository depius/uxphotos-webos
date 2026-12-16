# Security policy

## Report a security issue

Do not open a public issue or post a proof of concept in a discussion. Use [Report a vulnerability](https://github.com/depius/uxphotos-webos/security/advisories/new) under Security > Advisories. If the button is missing, no private reporting channel is confirmed here. Do not send sensitive information through a public issue, a donation page or an unverified contact.

Include the app version and build digest, platform, impact and the shortest reproduction using synthetic data. Omit real NAS addresses, passwords, vault files, PINs, one-time codes, session tokens, private keys, private media and raw logs. For an ordinary non-security problem, see [Contributing](CONTRIBUTING.md).

## Saved logins and 2FA

**Remember Me** can retain a reusable DSM password in a local encrypted vault. The record is scoped to the scheme, host, port and account. The same vault can hold independently verified certificate trust. Saving one does not authorize saving the other.

The four-digit PIN unlocks the vault on a fresh app start. It is local to UxPhotos, not a DSM password, a second factor or a certificate fingerprint. A fresh login with saved credentials still follows DSM policy. If DSM accepts the login, no OTP is requested. If DSM requests a supported one-time code, enter a fresh one. The TV does not store DSM sessions, OTPs or trusted-device identifiers between processes. It does not enroll a DSM trusted device.

The vault derives a key from the PIN and a random salt using PBKDF2-HMAC-SHA256 with 600,000 iterations. ChaCha20-Poly1305 protects the vault contents. There is no separate installation-local TV key in this storage design. A PIN has just **10,000 possibilities**. Anyone who copies the vault can test guesses offline. Privileged software can access secrets while the vault is unlocked. Encryption cannot prevent deletion, replacement with an older valid vault or compromise of the running TV.

Use a restricted account. Leave **Remember Me** off on shared or untrusted TVs. Keep independent access to DSM. There is no PIN recovery. A PIN prompt is not a screen lock for an already running session.

## Transport and certificates

Prefer HTTPS. UxPhotos checks the certificate chain and hostname by default. For an eligible private-IP exception, verify the entire SHA-256 leaf fingerprint independently before granting trust. The exception applies only to that HTTPS address and port. A changed certificate must not silently replace a saved fingerprint. [Verify a certificate](docs/NAS-HTTPS.md)

HTTP is a deliberate choice, not a fallback. It exposes the password, OTP, session and media in transit. A saved HTTP account requires an explicit **Sign in** action, including after session expiration. The vault does not protect network traffic.

## Sign-out and removal

Select **Sign out** to end local access and request removal of the saved login. If removal is pending, use **Retry removal**. Revoke the session through DSM if needed. Remove saved certificate trust separately. Neither sign-out nor cache clearing guarantees forensic erasure.

[Privacy](PRIVACY.md) · [Threat model](THREAT-MODEL.md) · [Fresh-start examples](docs/USER-GUIDE.md#what-happens-at-a-fresh-start)
