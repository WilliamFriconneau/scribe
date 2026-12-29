# Keys, passwords and recovery

A Scribe account can be opened in several ways. They all lead to the same
account and can coexist.

## Password and recovery codes

At first sign-in, the account sets a password (Argon2id). It can,
if desired, then generate ten single-use recovery codes in
**Account → Recovery codes** ("Compte → Codes de récupération"): each replaces the password once,
from "Mot de passe oublié" ("Forgot password") on the sign-in page. Regenerating them
invalidates the old ones.

These codes encrypt nothing. With plain SQLite storage, the database remains a
file readable by anyone with access to disk; only the SQLCipher passphrase, together with its recovery key, encrypts memory.

## Two-factor code (TOTP)

Optional. Enable it in **Connections** ("Connexions"): a QR code to scan with an
authentication application, then a six-digit code to confirm.
A password sign-in then asks for the code. Recovery codes
remain usable.

## Passkey

A passkey replaces the password: fingerprint, face or device code
(WebAuthn). It is bound to the account and the server address; it
cannot be used on another instance or for another account. Add one
from **Account** ("Compte"), remove it in the same place. The sign-in page
offers "Se connecter avec une clé d'accès" ("Sign in with a passkey").

Passkeys require HTTPS (or `localhost`). On an IP address without a
certificate, the browser refuses the ceremony.

## API keys (agents and MCP)

An API key lets an application (MCP assistant, desktop application, script) read and
write memory. It is shown only once at creation. An
application that can go through the sign-in page should rather use OAuth
(see `connect-assistant.md`), with no key to copy.

- **memory** scope: read, search, write, retire;
- **administration** scope: additionally logs, janitor, server status;
- optional expiry date; renewal and revocation from
  **Account → API keys (agents and MCP)** ("Compte → Clés API (agents et MCP)").

A revoked key immediately stops working. A key cannot read
another account's data.

## Encrypted database recovery key

This is another key, specific to SQLCipher storage, independent of the site
password. It is shown and downloaded when switching to SQLCipher, verified
by four characters, and can be regenerated from **Storage** ("Stockage"). Without it and
without the passphrase, encrypted data is permanently lost.
