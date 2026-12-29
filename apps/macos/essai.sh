#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# The app's trial from first launch to the note, against a server that runs
# here, then in a folder without one. It opens windows, signs in with Safari
# and types: for a CI machine or a VM, not for a desk in use. Screens land in
# build/captures.
set -eu
cd "$(dirname "$0")"
ici="$(pwd)"
racine="$(cd ../.. && pwd)"
banc="$(mktemp -d)"
audio="$banc/reunion.wav"
reunions="$banc/Mes reunions"
mkdir "$reunions"
for qui in fr-clair fr-sombre en-clair en-sombre; do mkdir -p "$banc/$qui/Mes notes"; done
# What another Mac left in the shared folder: one choice to take, one to ask.
for qui in fr-clair en-sombre; do
  mkdir "$banc/icloud-$qui"
  cat >"$banc/icloud-$qui/reglages.json" <<'JSON'
{"version":1,"reglages":{"proposer-les-appels":{"oui":false,"quand":100},"enregistrer-tout-seul":{"oui":true,"quand":100}}}
JSON
done
ffmpeg -loglevel error -f lavfi -i "sine=frequency=440:duration=120" -ar 48000 -ac 2 "$audio"

# What the other side says in the meetings of the trial, and a small speech
# model to read it: the real one weighs half a gigabyte.
voix="$banc/voix.wav"
qui="$(say -v '?' | awk '/fr_FR/ { print $1; exit }')"
[ -n "$qui" ] || { echo "aucune voix française sur ce Mac" >&2; exit 1; }
say -v "$qui" -o "$voix" --data-format=LEI16@22050 \
  "Bonjour à tous. Nous commençons par le budget de l'année prochaine, puis le calendrier."
modele="$racine/target/essai/ggml-tiny.bin"
empreinte=be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21
if ! echo "$empreinte  $modele" | shasum -a 256 -c - >/dev/null 2>&1; then
  mkdir -p "$(dirname "$modele")"
  curl -fsSL -o "$modele" \
    https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny.bin
  echo "$empreinte  $modele" | shasum -a 256 -c - >/dev/null
fi

cd "$racine"
cargo build --locked -p bridge --example banc
target/debug/examples/banc "$banc/adresse" >"$banc/journal" 2>&1 &
serveur=$!
trap 'kill "$serveur" 2>/dev/null || true; rm -rf "$banc"' EXIT
i=0
while [ ! -s "$banc/adresse" ]; do
  i=$((i + 1))
  [ "$i" -le 60 ] || { cat "$banc/journal" >&2; exit 1; }
  sleep 1
done
. "$banc/adresse"

cd "$ici"
xcodegen generate
rm -rf build/essai.xcresult build/captures
# macOS can still ask for the real microphone while the app reads back its own
# recordings, and XCUITest cannot click that question over the desktop widgets:
# it then stays up and every later trial fails. Closing it allows nothing and
# records no answer. The trials answer their own questions within seconds (the
# sign-in consent, for one): only a question still up after 20 s is closed.
while :; do
  if pgrep -x UserNotificationCenter >/dev/null 2>&1; then vu=$((${vu:-0} + 1)); else vu=0; fi
  if [ "$vu" -ge 20 ]; then
    pkill -x UserNotificationCenter 2>/dev/null &&
      echo "question système fermée sans réponse à $(date -u +%T)" >&2
    vu=0
  fi
  sleep 1
done &
veilleur=$!
trap 'kill "$serveur" "$veilleur" 2>/dev/null || true; rm -rf "$banc"' EXIT

fin=0
TEST_RUNNER_SCRIBE_BASE="$SCRIBE_BASE" TEST_RUNNER_SCRIBE_KEY="$SCRIBE_KEY" \
  TEST_RUNNER_SCRIBE_LOGIN="$SCRIBE_LOGIN" TEST_RUNNER_SCRIBE_PASSWORD="$SCRIBE_PASSWORD" \
  TEST_RUNNER_SCRIBE_AUDIO="$audio" TEST_RUNNER_SCRIBE_FOLDERS="$banc" \
  TEST_RUNNER_SCRIBE_FOLDER_REUNIONS="$reunions" TEST_RUNNER_SCRIBE_VOICE="$voix" TEST_RUNNER_SCRIBE_MODEL="$modele" \
  xcodebuild test -project "Loculus Scribe.xcodeproj" -scheme "Loculus Scribe" \
  -destination "platform=macOS" -derivedDataPath build -resultBundlePath build/essai.xcresult \
  CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual ${SCRIBE_SEULEMENT:+"-only-testing:Essai/$SCRIBE_SEULEMENT"} >build/essai.log 2>&1 || fin=$?
xcrun xcresulttool export attachments --path build/essai.xcresult --output-path build/captures || true
if [ "$fin" -ne 0 ]; then
  grep -E "error:|Test Case|\*\* TEST" build/essai.log | tail -40 >&2
  exit "$fin"
fi

# The other Mac's file came back whole, and the copy before it is kept.
if [ -z "${SCRIBE_SEULEMENT:-}" ] || [ "${SCRIBE_SEULEMENT:-}" = Synchronisation ]; then
  for qui in fr-clair en-sombre; do
    partage="$banc/icloud-$qui"
    for clef in proposer-les-appels enregistrer-tout-seul garder-l-audio icone-barre-des-menus app-ignor; do
      grep -q "$clef" "$partage/reglages.json" || { echo "réglage absent du fichier partagé : $clef ($qui)" >&2; cat "$partage/reglages.json" >&2; exit 1; }
    done
    [ -f "$partage/reglages.precedent.json" ] || { echo "pas de copie précédente ($qui)" >&2; exit 1; }
  done
  echo "== Ok : les réglages partagés =="
fi

# One class alone was asked for: its own result is the answer.
[ -z "${SCRIBE_SEULEMENT:-}" ] || exit 0

# The proof is on the server: the note is there, with the engine's words.
i=0
until curl -sf "$SCRIBE_BASE/mcp" -H "Authorization: Bearer $SCRIBE_KEY" -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"recall","arguments":{"query":"réunion de test"}}}' \
  | grep -q "Bonjour la réunion de test"; do
  i=$((i + 1))
  [ "$i" -le 30 ] || { echo "la note n'est pas arrivée" >&2; cat "$banc/journal" >&2; exit 1; }
  sleep 1
done
echo "== Ok : l'audio déposé est arrivé en note =="

# Without a server: one note and its audio, whole, in each folder.
for qui in fr-clair fr-sombre en-clair en-sombre; do
  dossier="$banc/$qui/Mes notes"
  note="$(find "$dossier" -name '*reunion.md')"
  [ -f "$note" ] && grep -q '^# reunion$' "$note" && cmp "$audio" "${note%.md}.wav" || {
    echo "la note du dossier manque ou son audio diffère ($qui)" >&2
    find "$dossier" >&2
    exit 1
  }
done
echo "== Ok : l'audio déposé est une note du dossier =="

# The meetings kept here: their words written, their sound gone.
ecrites=0
# Filed by year and month, like every note of a folder.
find "$reunions" -type f -name '*.md' >"$banc/ecrites"
while IFS= read -r note; do
  grep -q '^transcription: waiting' "$note" && { echo "sans texte : $note" >&2; exit 1; }
  grep -qi 'budget' "$note" || { echo "sans ses mots : $note" >&2; cat "$note" >&2; exit 1; }
  ecrites=$((ecrites + 1))
done <"$banc/ecrites"
[ "$ecrites" -eq 2 ] || { echo "2 notes de réunion attendues, $ecrites trouvées" >&2; exit 1; }
[ -z "$(find "$reunions" -type f ! -name '*.md' ! -name '.*')" ] || { echo "un audio est resté" >&2; find "$reunions" >&2; exit 1; }
echo "== Ok : les réunions sont écrites sur ce Mac, leur audio effacé =="
