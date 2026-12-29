# Storages

The event log is the single source of truth. A storage is only a
projection of this log: it shows the same memory, with its limits. Adding
a storage does not change memory; removing it does not delete it.

## SQLite (default)

A database in the application folder, in plaintext on disk. All
features are available: notes, bases, dashboards, history.
Protect the disk (FileVault, BitLocker, LUKS2) if the machine is not in a
safe place.

## SQLCipher (encrypted database)

The same database, encrypted with a passphrase of at least 10 characters.

- The passphrase is requested at setup, then after each
  restart: memory is locked until it is unlocked
  (`scribe unlock` as a rescue, or the `/unlock` page).
- A recovery key is shown and downloaded only once. It
  opens memory if the passphrase is lost. It is verified by
  four characters retyped at setup.
- From **Storage** ("Stockage"), the recovery key can be regenerated (the old one
  then stops working) and the database can be converted back to plaintext SQLite,
  with a warning and an encrypted copy kept next to it.

## Automatic unlock through TPM (Linux)

With a TPM 2.0 chip, the passphrase can be sealed by the chip so that
the service opens the database at startup, without intervention. The passphrase
remains valid if the chip disappears or if the motherboard changes. Disabling
the option does not touch data.

## Markdown folder

A folder on the server receives a `.md` copy of each note. It can be a
synced folder (OneDrive, Google Drive, Syncthing, iCloud): Scribe writes
the files, synchronization carries them.

- Each file carries a header: `id`, `space`, `title`, `tags`, `status`,
  `pinned`, `created`, `updated`, `source`.
- A change made by hand in the folder is read back and added to the
  log as an ordinary event: it appears in the history, and the
  last write wins.
- A `.md` file without a header becomes a note: its first heading serves as
  title, its folder serves as space.
- Scribe never deletes a file; deleting a copy does not delete the
  note, the copy comes back on the next synchronization.
- **Multiple storages:** enable only one synced folder per
  memory. Two folders that copy to each other would produce
  events in a loop.

Synchronization runs every minute when the folder is active, and the
**Synchronize now** ("Synchroniser maintenant") button triggers it on demand.
