#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Check to pass before any deployment: Rust tests then browser end to end.
set -eu
cd "$(dirname "$0")/.."
# Refuse non-English tracked file names: non-ASCII or common French words.
if command -v git >/dev/null 2>&1 && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  names="$(git ls-files)"
  bad="$(printf '%s\n' "$names" | LC_ALL=C grep -E '[^ -~]' || true)"
  if [ -n "$bad" ]; then
    printf 'Non-English file name (non-ASCII):\n%s\n' "$bad" >&2
    exit 1
  fi
  bad="$(printf '%s\n' "$names" | grep -inE '(^|[/_.-])(accueil|apercu|brancher|calendrier|carnet|cartes|catalogue|classer|compte|connexions|contenu|creation|deploiement|donnees|entendre|entrainement|espaces|exercices|fichier|fichiers|graphiques|lecture|lisezmoi|modele|objectifs|paiement|parametres|parole|recherche|reglage|reglages|regles|releve|reunions|sante|sauvegarde|seance|seances|signes|suivi|taches|utilisateur|valeur|voix)([/_.-]|$)' || true)"
  if [ -n "$bad" ]; then
    printf 'Non-English file name (French word):\n%s\n' "$bad" >&2
    exit 1
  fi
fi
# On a shared machine, builds are throttled: 2 jobs, capped memory (RAM is not
# affected by nice), low CPU weight, I/O in idle class. No effect in CI or without systemd-run.
if [ -z "${ARCULA_CHECK_SCOPED:-}" ] && [ -z "${CI:-}" ] && command -v systemd-run >/dev/null 2>&1 \
  && systemd-run --user --scope -q -p MemoryMax=4G true >/dev/null 2>&1; then
  export ARCULA_CHECK_SCOPED=1 CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
  exec systemd-run --user --scope -q -p MemoryMax=4G -p CPUWeight=20 nice -n 19 ionice -c 3 "$0" "$@"
fi
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
cargo test --locked
cargo test --locked --features bots
# The bots feature is off at run time unless ARCULA_BOTS is set, so the other end-to-end scripts are unaffected.
cargo build --locked --features bots
(cd scripts/e2e && npm ci --no-audit --no-fund && npx playwright install ${CI:+--with-deps} chromium ${CI:+webkit})
# Contract of the write calls that clients depend on (tests/contract).
python3 -I tests/contract/contract.py "${CARGO_TARGET_DIR:-target}/debug/scribe"
python3 -I tests/contract/contract.py "${CARGO_TARGET_DIR:-target}/debug/scribe" --command-api
node scripts/e2e/dashboards.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/apps.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/charts.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/connect.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/connection-map.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/bots-mcp.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/assistants.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/oauth.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/ellipsis.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/reading.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/spaces.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/search.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/goals.mjs examples/apps/training.app.html
node scripts/e2e/bots-migration.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
# The Scribe 2 interface: unit tests of the front end, then the browser scripts of each screen.
node --test scripts/ui-unit/*.test.mjs
node scripts/e2e/ui-frame.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/chat.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/lawstodo.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/memfiles.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/config.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/ui-tree.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/new-folder.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/tree-live.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/ui-status.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
node scripts/e2e/harness.mjs "${CARGO_TARGET_DIR:-target}/debug/scribe"
