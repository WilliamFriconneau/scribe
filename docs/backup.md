# Backing up and restoring

Memory is not in a single file: each account has its database, under
`accounts/<account>/`. **Back up the whole data folder**, not only
`arcula.db`. On Linux with the service: `/var/lib/arcula`. For macOS and
Windows, see [the guide](install-desktop.md).

## Backing up

```sh
sudo systemctl stop arcula
sudo tar czf arcula-sauvegarde-$(date +%F).tgz -C /var/lib arcula
sudo systemctl start arcula
sudo tar tzf arcula-sauvegarde-$(date +%F).tgz | grep accounts/
```

The last command must show each account's database.

The archive contains all memory in plaintext: keep it encrypted, somewhere
other than this machine.

After a successful and verified backup, record it: the `status` tool then shows
its date (`last_backup_at`) instead of `null`.

```sh
sudo -u arcula scribe backup-done
```

## Restoring

This replaces current memory with the backup's. The old one is set
aside, not erased.

```sh
sudo systemctl stop arcula
sudo mv /var/lib/arcula /var/lib/arcula.avant-$(date +%F-%H%M)
sudo tar xzf arcula-sauvegarde-AAAA-MM-JJ.tgz -C /var/lib
sudo chown -R arcula:arcula /var/lib/arcula
sudo systemctl start arcula
```

Automatic backup to a NAS (WebDAV) will be built into the application.
