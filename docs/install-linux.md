# Installing on Linux

On macOS and Windows, see [Installing on macOS or Windows](install-desktop.md).

## What it is

Scribe (the command is `scribe`; the old `arcula` remains an alias) is a server: the computer hosting it must stay on for
memory to be available. The default installation opens no port to the
outside; the server listens on `127.0.0.1`.

It requires 64-bit Linux for Intel or AMD processors (x86_64), with systemd:
Debian 12 or newer, Ubuntu 22.04 or newer, Arch. There is not yet
a program for ARM processors (Raspberry Pi).

## Downloading and installing

Ready-to-use programs are published for Linux, macOS and Windows: no
Git or Rust to install. On the repository's releases page, take
the archive `scribe-<version>-x86_64-linux.tar.gz` (the `.sha256` file with the same
name lets you check the download), then:

```sh
sha256sum -c scribe-<version>-x86_64-linux.tar.gz.sha256
tar -xzf scribe-<version>-x86_64-linux.tar.gz
cd scribe-<version>-x86_64-linux
sudo ARCULA_BIN=./scribe sh install-linux.sh
```

To build it yourself (development): `cargo build --release`, then
`sudo ARCULA_BIN=./target/release/scribe sh scripts/install-linux.sh`.

The script:

1. creates an `arcula` system user;
2. installs the `scribe` and `arcula` (alias) commands in `/usr/local/bin`;
3. creates the database in `/var/lib/arcula`;
4. installs and starts a systemd service: starts at boot, restarts by itself.

## First run

Open <http://127.0.0.1:8791> on this computer: the page creates the first account,
which becomes owner, and shows an access key only once. Keep it
in your password manager.

The machine has no screen? From your computer, open a tunnel then the same
address in your browser:

```sh
ssh -L 8791:127.0.0.1:8791 your-user@machine-address
```

## Keeping the machine on

A sleeping machine no longer answers. On a headless server, there is in
general nothing to do. On a desktop or laptop, disable
automatic sleep in the energy settings, or:

```sh
sudo systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target
# to go back: the same line with "unmask"
```

## First account on the command line (optional)

```sh
sudo -u arcula scribe account create alice --email alice@example.com
sudo -u arcula scribe key create alice --label mon-assistant
```

The key is shown only once. Keep it. Commands that touch
memory (`account`, `key`, `onboarding`) are run with `sudo -u arcula`.

## Listening on the local network

By default, only the computer itself can connect. To allow the
local network:

```sh
sudo systemctl edit arcula.service
# add:
# [Service]
# ExecStart=
# ExecStart=/usr/local/bin/scribe serve --bind 0.0.0.0:8791
sudo systemctl daemon-reload && sudo systemctl restart arcula
```

Only do this on a trusted network: the site and `/mcp` then have only
the key as protection.

## Giving a public address

For online assistants to reach the server, it needs an HTTPS address: see
[With a domain name](domaine.md) or
[With Tailscale](tailscale.md), which do not require a Loculus account.

## Checking

```sh
systemctl status arcula
curl http://127.0.0.1:8791/healthz
```

If the service does not start: `sudo journalctl -u arcula -n 30`.

## Updating

First make a [backup](backup.md). Download the new archive,
unzip it and, from its folder, run the same command again:

```sh
sudo ARCULA_BIN=./scribe sh install-linux.sh
scribe --version
```

Memory and your settings (`systemctl edit`) are kept.

## Next

[Backing up](backup.md) · [Uninstalling](uninstall.md) ·
[Connecting an assistant](connect-assistant.md)

## Automatic unlock through TPM

With a SQLCipher database and a TPM 2.0 chip, the service can unlock
itself at startup. See [tpm.md](tpm.md): `scribe tpm status`, `enroll`,
`disable`, `reenroll`, and `scribe unlock` as a rescue. Scribe modifies neither
boot, nor the bootloader, nor LUKS.
