# Migrating to another machine

All memory fits in the data folder (`/var/lib/arcula` by
default): the database, one database per account under `accounts/`, and backups.
A move is a copy of this folder, then stopping the old
instance.

## 1. Back up and stop

```sh
sudo systemctl stop arcula
sudo tar czf arcula-complet-$(date +%F).tgz /var/lib/arcula
```

The backup contains memory in plaintext if the storage is SQLite: encrypt
the archive (age, GPG) before moving it.

## 2. Prepare the new machine

Install Scribe as for a fresh installation, without creating the first
account:

```sh
cargo build --release
sudo ARCULA_BIN=./target/release/arcula sh scripts/install-linux.sh
sudo systemctl stop arcula
```

## 3. Copy the data

```sh
sudo rm -rf /var/lib/arcula/*
sudo tar xzf arcula-complet-XXXX.tgz -C /
sudo chown -R arcula:arcula /var/lib/arcula
sudo chmod 700 /var/lib/arcula
```

If the old database was encrypted with SQLCipher, the new machine will ask
for the passphrase on first start. The recovery key remains valid.
TPM unlock is bound to the chip: enable it again on the new machine
(**Storage → TPM**, "Stockage → TPM"), it is not copied.

## 4. Start and check

```sh
sudo systemctl start arcula
curl -sS http://127.0.0.1:8791/healthz
```

Open the site, check the number of notes and the history, then connect the
assistants to the new address. Never let two instances write to
two copies of the same log: keep the old one stopped.

## 5. Address and certificates

Passkeys are bound to the server address. If the address
changes, register them again. API keys continue to work; revoke
those you no longer want.
