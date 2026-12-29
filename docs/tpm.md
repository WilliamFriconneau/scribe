# Automatic unlock through TPM (Linux)

With SQLCipher encrypted storage, the database opens with a passphrase.
On Linux, Scribe can seal this passphrase in the TPM 2.0 chip so that the
service unlocks by itself at startup.

The passphrase remains the backup key: the TPM is only a second
wrapper. A wiped TPM, a changed motherboard or a moved disk
unlocks by hand, without loss.

## Requirements

- Linux with systemd 250 or newer (`systemd-creds`, `systemd-analyze`).
- An active TPM 2.0 chip: `systemd-analyze has-tpm2`.
- The database in SQLCipher format.

Without a TPM, the option is greyed out in **My account > Storage** ("Mon compte > Stockage") with the reason, and
the commands refuse enrollment.

Scribe touches neither boot, nor the bootloader, nor LUKS, nor PCRs. It only
writes a credential file and a unit drop-in.

## Commands

```sh
# Status: TPM present, enrollment, last unsealing error.
scribe tpm status
scribe tpm status --json

# Seal the passphrase (entered on the terminal, never as an argument).
sudo scribe tpm enroll

# Revoke: the database remains encrypted with the passphrase.
sudo scribe tpm disable

# After a motherboard change: revoke then seal again.
sudo scribe tpm reenroll

# Rescue: open the database with the passphrase and serve.
sudo systemctl stop arcula
sudo scribe unlock
```

`scribe tpm enroll` first checks that the passphrase really opens the database, then
seals the key with `systemd-creds encrypt --with-key=tpm2`. The passphrase only goes
through pipes: it is never written in plaintext to disk, never
visible in the process list and never in logs.

## Files

- `$ARCULA_DATA_DIR/tpm/arcula-db-key.cred`: sealed credential (0600).
- `$ARCULA_DATA_DIR/tpm/state.json`: enrollment date and last error.
- `$ARCULA_DATA_DIR/tpm/audit.log`: enrollment, revocation, unsealing failures.
- `/etc/systemd/system/arcula.service.d/10-tpm.conf`: drop-in with
  `LoadCredentialEncrypted=arcula-db-key:...`.

`ARCULA_TPM_DIR` and `ARCULA_SYSTEMD_UNIT_DIR` move these paths (tests and
non-standard installations).

## Interface

In **My account > Storage** ("Mon compte > Stockage"), the switch shows:

- **Unlocks by itself at startup** ("Se déverrouille seule au démarrage") when enrollment is active;
- **Locked after each restart** ("Verrouillée après chaque redémarrage") when it is not.

The page lets you enable it (passphrase requested in the form) and
disable it. The action is reserved to the instance owner.

## What this protects

- Disk theft alone, copying files, unmounted backup.
- The same level as LUKS2 with TPM.

## What this does not protect

- A powered-on, unlocked machine.
- Root access while the service is running.
- A compromised TPM or modified firmware.

## Outside Linux

macOS and Windows are not covered by this batch: the option remains unavailable
and the database opens with the passphrase. The equivalents (Keychain,
DPAPI/TPM Windows) require another implementation of the `Tpm` trait.
