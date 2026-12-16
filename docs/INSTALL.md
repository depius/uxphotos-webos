# Install UxPhotos 1.0.30

You need a computer, an LG webOS TV with a compatible installation route and a trusted copy of the native ARM package. A Synology account is not needed for **Explore demo**. Check the [hardware evidence](COMPATIBILITY.md) first. These steps do not certify every model or installation method.

## Check the package

1. Download the [ARM IPK](https://github.com/depius/uxphotos-webos/releases/download/v1.0.30/com.github.depius.uxphotos_1.0.30_arm.ipk) or [build one from source](DEVELOPER-GUIDE.md). Do not use a diagnostic, Media Test or DEV package.
2. Check the file name: `com.github.depius.uxphotos_1.0.30_arm.ipk`. The application ID is `com.github.depius.uxphotos`.
3. In PowerShell, open the folder that contains the IPK. Run:

```powershell
Get-FileHash .\com.github.depius.uxphotos_1.0.30_arm.ipk -Algorithm SHA256
```

4. Compare the full result with the SHA-256 in [SHA256SUMS.txt](https://github.com/depius/uxphotos-webos/releases/download/v1.0.30/SHA256SUMS.txt). **Stop if the digest differs.** Two candidate builds can use the same filename. A checksum alone does not establish who built the file.

## Prepare the TV

If the TV already has a working installation route, keep it. Do not change the TV's system software to follow this guide.

For LG Developer Mode:

1. Connect the TV and computer to the same network.
2. Install and open **Developer Mode** on the TV. Sign in with an LG developer account.
3. Turn on **Dev Mode Status**. Wait for the TV to restart.
4. Open **Developer Mode** again. Turn on **Key Server**.
5. Open [webOS Dev Manager](https://github.com/webosbrew/dev-manager-desktop) on the computer. Add the TV using its IP address and the Developer Mode connection. Enter the TV's pairing passphrase when asked. Do not share that passphrase.

See [LG's Developer Mode guide](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app). Check the remaining session time. LG can remove Developer Mode apps when the mode expires and the TV restarts.

## Install and open

1. Select the TV in webOS Dev Manager.
2. Open **Apps**. Select **Install** and choose the verified IPK.
3. Wait for the app to appear in the installed list. Open **UxPhotos** from the TV launcher.
4. For a first check, select **Explore demo**. To use your own library, follow the [connection guide](USER-GUIDE.md).

## Update an existing installation

Keep the previous IPK and make sure you can sign in to DSM independently. Close UxPhotos completely. Install the new package over the existing app with the same ID. Do not uninstall first. If the installer refuses the update, stop and record the error without sharing private connection details.

An earlier passphrase vault may require [one-time conversion to a PIN](USER-GUIDE.md#earlier-vaults). Older builds cannot read the converted vault. Do not assume a downgrade is available. App removal or Developer Mode expiry can remove local state.

## If installation fails

- **No connection to the TV:** check the TV address, network and Developer Mode session.
- **No launcher tile:** verify the installed app ID and the selected device.
- **The app closes before Welcome:** note the exact package digest, model, webOS version and installation route. This can be a native runtime issue. Changing your DSM password will not fix a launch failure.
- **Demo works but the library does not:** check [NAS access and certificate trust](NAS-HTTPS.md) before you reinstall.

[Known limitations](../KNOWN-ISSUES.md) · [Back to UxPhotos](../README.md)
