#!/bin/sh
# Scribe — local install on Linux (Arch, Debian, Ubuntu).
# Starts the server on 127.0.0.1, without opening any port to the outside.
set -eu

BIN="${ARCULA_BIN:-scribe}"
PREFIX="${PREFIX:-/usr/local}"
DATA="${ARCULA_DATA_DIR:-/var/lib/arcula}"
USER_NAME="${ARCULA_USER:-arcula}"
BIND="${ARCULA_BIND:-127.0.0.1:8791}"

say() { printf '%s\n' "$*"; }

if [ "$(id -u)" -ne 0 ]; then
  say "This install needs root rights (sudo)."
  exit 1
fi

if [ ! -x "$BIN" ] && ! command -v "$BIN" >/dev/null 2>&1; then
  say "Binary not found. Download the Linux archive from the releases page, unpack it,"
  say "then, from its folder: sudo ARCULA_BIN=./scribe sh install-linux.sh"
  say "(The old arcula command is still available: ARCULA_BIN=./arcula also works.)"
  say "(In development: cargo build --release, then ARCULA_BIN=./target/release/scribe.)"
  exit 1
fi

if ! id -u "$USER_NAME" >/dev/null 2>&1; then
  useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin "$USER_NAME"
fi

install -d -o "$USER_NAME" -g "$USER_NAME" -m 700 "$DATA"

SRC="$(command -v "$BIN" || printf '%s' "$BIN")"
install -m 755 "$SRC" "$PREFIX/bin/scribe"
install -m 755 "$SRC" "$PREFIX/bin/arcula"

runuser -u "$USER_NAME" -- env ARCULA_DATA_DIR="$DATA" "$PREFIX/bin/scribe" init >/dev/null
runuser -u "$USER_NAME" -- env ARCULA_DATA_DIR="$DATA" "$PREFIX/bin/scribe" service print --bind "$BIND" \
  > /etc/systemd/system/arcula.service

systemctl daemon-reload
systemctl enable arcula.service
# Restarts even an active service: this is what applies an update.
systemctl restart arcula.service

say ""
say "Scribe is installed."
say "  local address : http://$BIND"
say "  data          : $DATA"
say ""
say "Create the first account:"
say "  sudo -u $USER_NAME scribe account create <name>"
say "  sudo -u $USER_NAME scribe key create <name> --label <assistant>"
say ""
say "The old arcula command is installed as an alias of scribe."
say "The port is only open on this machine. See the remote access guide in docs/."
