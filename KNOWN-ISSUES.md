# Known limitations and workarounds

- **TV coverage:** a compatible loader and matching library symbols do not prove installation, playback or durable storage. See the [evidence by platform](docs/COMPATIBILITY.md).
- **Saved login:** the PIN vault needs usable local storage. A copied vault is vulnerable to offline guessing. It does not preserve DSM sessions or bypass a fresh code request. On a shared TV, leave **Remember Me** off. [Sign-in examples](docs/USER-GUIDE.md#what-happens-at-a-fresh-start)
- **Direct connection only:** the native TV package does not provide QuickConnect relay, phone login or push approval through Secure SignIn. Use an authorized direct address and a supported DSM authentication method. Do not disable 2FA to resolve an error.
- **Shared collections:** Shared Space access and received shares depend on separate DSM permissions. Verify the same account in Synology Photos. People, Places and Map also depend on available metadata and indexing.
- **Display:** the reference B7 exposed a Full HD photo surface despite its 4K panel. [Hardware notes](HARDWARE.md)
- **Video:** file structure, profile, orientation, audio and firmware support differ. If a thumbnail loads but playback fails, compare with a known working clip. Record the format and the scope of the affected library, not the private filename or URL. Successful gallery access does not prove video playback.
- **Installation and updates:** Developer Mode can expire. Do not uninstall a working version to force an update. Older builds cannot read a vault converted to the PIN format. [Installation](docs/INSTALL.md)

For other issues, see [Contributing](CONTRIBUTING.md). Use the [security policy](SECURITY.md) for sensitive reports.
