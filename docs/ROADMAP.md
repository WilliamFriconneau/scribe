# Roadmap

## Milestones (agent-days)

| Milestone | Content | Days |
|---|---|---|
| J0 | Foundation: log, state, accounts/keys, `/mcp` HTTP and STDIO, SQLite | 10 |
| J1 | SQLite and SQLCipher storages, lock on restart, re-imported switch | 12 |
| J2 | Site: reading, search, editing, todos, bases, dashboards, history | 12 |
| J3 | Markdown folder in both directions, reconstruction from the folder | 10 |
| J4 | Google Drive (Docs and Sheets, "to remember" Doc) | 10 |
| J5 | Import/export per storage, import of the current Scribe export | 8 |
| J6 | Onboarding and product page | 6 |
| J7 | Janitor and memory features (Mem0/Hindsight) | 12 |
| J8 | Linux packages (Arch, Debian) and updates | 6 |
| J9 | Free loculus relay, end-to-end TLS by SNI | 12 |
| J10 | macOS and Windows packages | 10 |

## Two base storages, named as such

- **SQLite**: plain database, available immediately after a restart.
  Default at installation. Backups remain encrypted, with a separate key.
- **SQLCipher**: database encrypted with a passphrase the machine does not keep.
  After each restart, memory is **locked**: `/mcp` answers
  "memory locked, unlock at <address>" and refuses writes
  (no plaintext queueing). The site always shows the state.

## Storage compatibility matrix

✓ native, — missing or degraded (the canonical state keeps everything, the storage shows less).

| Type | SQLite | Markdown / Obsidian | Google Drive |
|---|---|---|---|
| Dated note | ✓ | ✓ (file + frontmatter) | ✓ (Doc) |
| Pinned todo | ✓ | ✓ (`pinned` property) | — |
| Instructions | ✓ | ✓ | ✓ (text) |
| Confirmed state | ✓ | ✓ (status) | ✓ (status line) |
| Replacement + history | ✓ | — (previous versions only with git) | — |
| Motivated retirement | ✓ | ✓ (status, kept file) | ✓ (text) |
| Linked copies | ✓ | — (separate files) | — |
| Bases (tables) | ✓ | — (`.base` Bases not written) | — |
| Dashboards | ✓ | — | — |
| Links and graph | ✓ | ✓ (wikilinks, graph view) | — |
| Entities | ✓ | — (plain notes) | — |
| Attachments | ✓ | ✓ (folder files) | ✓ (Drive files) |
| Health | ✓ | ✓ (JSON notes) | — |

Each limited storage shows a warning in onboarding and
settings: "Ce stockage ne garde pas les tableaux de bord : vous les verrez seulement sur le site." ("This storage does not keep dashboards: you will see them only on the site.")

## Priority journey (05/12)

1. Setup: storage cards in a bento grid. SQLite recommended and selected
   by default; SQLCipher with "I understand" about locking; Folder
   (server or synced: Drive, OneDrive, iCloud, Dropbox, Syncthing) active;
   Google Docs (Gemini, NotebookLM) greyed out as "soon". Short pros and
   cons on each card, warning from two storages.
2. Import: Scribe export (49 spaces, 21,920 notes, 2 aliases) from the site,
   progress, per-space count compared; zip or folder in a stream; server files
   already present offered without upload.
3. Reading: spaces, notes, pinned todos, instructions, search, bases
   (columns and CSV rows), history, dashboards in the export format.
4. Site sign-in: username and password (Argon2id), recovery
   codes, WebAuthn passkey and TOTP, revocable sessions, CSRF. The `ark_` key
   is used only by assistants. Optional Google/GitHub SSO per instance.
5. Markdown projection on write (forward direction), then picking up manual
   changes (reverse direction). Streaming reading of cloud folders, reported
   conflicts, files on demand.

## J1: SQLCipher options

- Automatic unlock at startup through TPM 2.0 on Linux:
  `systemd-creds encrypt --with-key=tpm2`, unit with
  `LoadCredentialEncrypted=`. Key always wrapped twice (TPM and passphrase
  or recovery code): a wiped TPM or a changed motherboard
  unlocks by hand, without loss.
- Secure Boot PCRs only as an advanced option, with the warning that a
  kernel or firmware update may require manual unlocking.
- What this protects: disk theft alone, copying files. What it does not
  protect: a powered-on machine, root rights. Same level as LUKS2 with TPM.
- Without a detected TPM, the option is greyed out with the reason.
- The installer touches neither boot, nor the bootloader, nor PCRs.

## After the 05/12 batches: opening (L7)

- AGPL-3.0 license instead of PolyForm, in LICENSE, headers and README.
- Audit of the repository and all history before publication (names, addresses,
  hosts, IPs, tailnet, paths, tokens, internal mentions). If anything
  appears: new public repository from the clean tree, generic author, private
  repository intact.
- gitleaks in CI, plus a personal data check on each PR.
- Bilingual documentation on GitHub Pages, generated from docs/: installing,
  setup, storages, keys and recovery, migrating, multiple
  users, local and Tailscale access, HTTP and STDIO assistants, CLI and MCP
  (generated reference), providers and janitor, backups, security, FAQ,
  "3 years later" help.
- List of features actually delivered, reviewed before any public switch.

## Contracts to keep

`health_ingest` (vitals_day, sleep_night, body, workout) and symptom notes
(`symptome`, `signe/<slug>`, dated JSON) remain accepted as they are.

## Reconstruction from a Markdown folder

Each file's frontmatter carries: stable id, status, version and date,
tags and links, space, source. A file added by hand without an id becomes a
note; a deleted file becomes a retirement, never an erasure.
