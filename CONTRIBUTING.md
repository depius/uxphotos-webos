# Contributing to UxPhotos

For an ordinary bug, reproduce it with **Explore demo** or synthetic data if possible. Describe the starting screen, actions, expected result and observed result. Include the UxPhotos version and build digest. For a TV result, add the model, webOS version and installation method. Label desktop, guest and physical results separately.

Do not include real addresses, credentials, personal media or raw diagnostic logs. **Do not post a security concern in a public issue.** Follow the [security policy](SECURITY.md).

## Code and assets

1. Keep changes focused. Preserve the ARMv7 target, native controls, account separation and 13 interface languages.
2. Add a regression test. Follow the [developer guide](docs/DEVELOPER-GUIDE.md) to prepare dependencies and run checks.
3. State what you tested and what remains unverified. A simulator result does not qualify a TV.
4. Use original or redistributable assets. Record attribution and license obligations in the [third-party notices](THIRD-PARTY-NOTICES.md).
5. Keep private captures, packages, credentials, diagnostics and build output out of source control. Include only reviewed documentation images under `docs/media/`.
