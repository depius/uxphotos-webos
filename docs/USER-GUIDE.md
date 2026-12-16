# Connect UxPhotos to Synology

Start with the [installation guide](INSTALL.md). To browse sample content without signing in, select **Explore demo** on the welcome screen.

All examples below are English Windows simulator screens. The connection form is blank. The PIN, verification and certificate examples use synthetic data. Never copy a sample fingerprint into your own trust decision.

## First connection

1. Use a regular DSM account. Give it access to Synology Photos and only the libraries you need.
2. Select **Connect to Synology**. Choose **HTTPS**.
3. Enter the **NAS address** and **Port** separately. The default DSM HTTPS port is 5001. Use your actual port if it differs.
4. Select **Test connection**. This checks access to the service, not your password or permission to view photos.
5. If the app shows a certificate warning, follow [Certificate review](#certificate-review) before you continue.
6. Enter your **DSM username** and **DSM password**. On a shared TV, leave **Remember Me** off.
7. For an optional saved login, select **Remember Me** before signing in. If prompted, set and confirm a four-digit local PIN. Use the remote arrows and **OK** to select each digit.
8. Select **Sign in**. Enter a verification code only if DSM requests one.

[![Connection form without personal credentials](media/15-connection.png)](media/15-connection.png)

## What happens at a fresh start

A fresh start means UxPhotos starts a new process. Returning to a running app after using the TV Home screen is not necessarily a fresh start.

If an encrypted vault exists, enter the four-digit PIN. Select **Unlock storage** if the keypad is not already open. The PIN unlocks the vault on this TV. UxPhotos does not send it to DSM.

[![Local PIN keypad for a synthetic vault](media/18-pin-unlock.png)](media/18-pin-unlock.png)

With a valid saved **HTTPS** login, a reachable NAS and a trusted certificate, UxPhotos starts a new DSM login after unlock.

| DSM response | What to do |
|---|---|
| **No second factor required.** DSM accepts the username and password. | The library opens. You do not need a verification code. |
| **A supported one-time code is required.** DSM challenges the new login. | Enter the current code from your authenticator. Select **Verify and sign in**. The library opens after DSM accepts the code. |

A DSM policy can require two-factor authentication (2FA) even if you did not enable it personally. The app does not save one-time codes, reuse a DSM session across fresh starts or enroll the TV as a trusted DSM device. Phone approval notifications are not supported.

[![DSM verification code request using a test account](media/19-otp.png)](media/19-otp.png)

- **No saved login:** sign in manually. A vault can contain certificate trust without a saved password.
- **Saved HTTP login:** after unlocking, select **Sign in** to send credentials. Repeat that action if the session expires. HTTP exposes passwords, codes and media to network observers. Prefer HTTPS.
- **Safe start:** use **Retry** only after you confirm the connection details.
- **Vault unavailable:** close and reopen UxPhotos. Do not assume a missing or inaccessible file is a new vault. There is no PIN recovery. Protect your independent access to DSM.

## Certificate review

Use a trusted certificate whenever possible. For an eligible local certificate, verify all 32 bytes of its SHA-256 fingerprint independently. If any byte differs, select **Cancel**. See the [complete HTTPS instructions](NAS-HTTPS.md).

[![Certificate review showing a synthetic test fingerprint](media/20-certificate.png)](media/20-certificate.png)

Trust for a session ends when the session ends. Saving certificate trust is a separate choice from **Remember Me**. A certificate change requires new verification.

## Browse the library

- Use the arrow keys to move focus, **OK** to open an item and **Back** to return.
- Choose **Timeline** to browse by date. Open **People** or **Places** if the NAS provides those collections.
- In **Map**, use **Fit photographs** to find visible positions. Photos without coordinates may not appear. Turn off **Online maps** to stop new tile downloads.
- Check **Shared Space** for the common library and **Shared With Me** for items shared with your account. Access to one does not grant access to the other.
- In the photo viewer, use **Left** and **Right** to change photos. Start a slideshow or use **Photo Frame** for continuous viewing.
- Open **Settings** to adjust the appearance, photo information and privacy options. See the [gallery](GALLERY.md).

## Sign out and clear data

Select **Sign out** to end the local session and request removal of the saved login. If removal is pending, select **Retry removal**. Check DSM separately if you need to revoke remote access. The saved certificate is separate. Use **Trusted NAS certificate** to review or remove trust.

Use **Clear local cache** to remove cached images, map tiles and the library index. Clearing the cache does not sign you out. Removing a saved login is not a guarantee of secure erasure.

## Earlier vaults

If the app asks for your old passphrase, unlock the old vault once. Set and confirm a four-digit PIN. Cancelling before the final confirmation leaves the old vault unchanged. An older build cannot read the converted vault. If conversion does not finish, close and reopen UxPhotos before trying again.

## Troubleshooting

If a code fails, check the NAS and phone clocks. Wait for a new code. Do not disable 2FA to work around an error. If a folder is empty, check access in Synology Photos with the same account. See [known issues](../KNOWN-ISSUES.md) and [privacy guidance](../PRIVACY.md) before you share any diagnostics.
