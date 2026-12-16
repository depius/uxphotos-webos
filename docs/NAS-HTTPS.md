# Verify a local NAS certificate

After [installing UxPhotos](INSTALL.md), select **Connect to Synology**. Choose **HTTPS**. Enter the NAS address and actual DSM HTTPS port. Select **Test connection**.

## If the certificate is trusted

A valid certificate must match the address and chain to a trusted issuer. If the connection succeeds, continue with [sign-in](USER-GUIDE.md#first-connection). You do not need a certificate exception.

## If the app offers certificate review

This option applies to eligible local HTTPS endpoints. It is not a way to ignore every TLS error.

1. Select **Review NAS certificate**. The inspection uses a TLS handshake without a login or HTTP request.
2. Obtain the public leaf certificate from the NAS administrator or a separately trusted administrative connection. Verify that DSM assigns it to the service and port you use. A list of installed certificates does not identify which one the service presents. [DSM certificate settings](https://kb.synology.com/en-us/DSM/help/DSM/AdminCenter/connection_certificate)
3. Use only the public certificate. Never move a private key to the TV. For a PEM file, run this command on a trusted computer with OpenSSL:

```text
openssl x509 -in certificate.pem -noout -fingerprint -sha256
```

4. Compare **all 32 bytes** with the two lines on the [review screen](USER-GUIDE.md#certificate-review). Ignore letter case and separators only. If you cannot verify the value independently, the certificate is outside its validity period or any byte differs, select **Cancel**.
5. After a match, choose the action the app offers. **Trust for this session** does not save the exception. **Verify and save** stores trust for that specific HTTPS host and port if the protected write succeeds. Set a local PIN if requested. If the write fails, do not assume the exception was saved.
6. If you started with **Test connection**, return to the form and select **Sign in**.

## If a certificate changes

Stop and confirm the replacement with the NAS administrator. Check the address, port and TV clock. Never switch to HTTP to dismiss an unexpected certificate warning.

Use **Settings → Connection → Trusted NAS certificate** to review a stored entry. **Remove saved trust** can sign out the affected connection and clear its saved login. Verify the replacement independently before approving it. Saving a certificate never grants consent to save a DSM password.

[Security policy](../SECURITY.md) · [User guide](USER-GUIDE.md)
