#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# The app's trial from first launch to the note, against a server that runs
# here, then in a folder without one. It opens windows, signs in with Safari
# and types: for a CI machine or a VM, not for a desk in use. Screens land in
# build/captures.
set -eu
cd "$(dirname "$0")"
here="$(pwd)"
root="$(cd ../.. && pwd)"
sandbox="$(mktemp -d)"
audio="$sandbox/meeting.wav"
meetings="$sandbox/My meetings"
mkdir "$meetings"
for variant in fr-light fr-dark en-light en-dark; do mkdir -p "$sandbox/$variant/My notes"; done
# What another Mac left in the shared folder: one choice to take, one to ask.
for variant in fr-light en-dark; do
  mkdir "$sandbox/icloud-$variant"
  cat >"$sandbox/icloud-$variant/settings.json" <<'JSON'
{"version":1,"settings":{"proposer-les-appels":{"oui":false,"quand":100},"enregistrer-tout-seul":{"oui":true,"quand":100}}}
JSON
done
ffmpeg -loglevel error -f lavfi -i "sine=frequency=440:duration=120" -ar 48000 -ac 2 "$audio"

# What the other side says in the meetings of the trial, and a small speech
# model to read it: the real one weighs half a gigabyte.
voice="$sandbox/voice.wav"
speaker="$(say -v '?' | awk '/fr_FR/ { print $1; exit }')"
[ -n "$speaker" ] || { echo "no French voice on this Mac" >&2; exit 1; }
say -v "$speaker" -o "$voice" --data-format=LEI16@22050 \
  "Bonjour à tous. Nous commençons par le budget de l'année prochaine, puis le calendrier."
model="$root/target/trial/ggml-tiny.bin"
checksum=be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21
if ! echo "$checksum  $model" | shasum -a 256 -c - >/dev/null 2>&1; then
  mkdir -p "$(dirname "$model")"
  curl -fsSL -o "$model" \
    https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny.bin
  echo "$checksum  $model" | shasum -a 256 -c - >/dev/null
fi

cd "$root"
cargo build --locked -p bridge --example trial_server
target/debug/examples/trial_server "$sandbox/address" >"$sandbox/journal" 2>&1 &
server=$!
trap 'kill "$server" 2>/dev/null || true; rm -rf "$sandbox"' EXIT
i=0
while [ ! -s "$sandbox/address" ]; do
  i=$((i + 1))
  [ "$i" -le 60 ] || { cat "$sandbox/journal" >&2; exit 1; }
  sleep 1
done
. "$sandbox/address"

cd "$here"
xcodegen generate
rm -rf build/trial.xcresult build/captures
# macOS can still ask for the real microphone while the app reads back its own
# recordings, and XCUITest cannot click that question over the desktop widgets.
# The trial that sees its refusal button says so on the pasteboard, and the
# question is closed here: nothing is allowed and no answer is recorded. Any
# other question, the sign-in consent for one, stays for the trials to answer.
printf '' | pbcopy
while :; do
  if [ "$(pbpaste 2>/dev/null)" = "scribe-trial:close-question" ]; then
    pkill -x UserNotificationCenter 2>/dev/null &&
      echo "system question closed without an answer at $(date -u +%T)" >&2
    printf '' | pbcopy
  fi
  sleep 1
done &
watcher=$!
trap 'kill "$server" "$watcher" 2>/dev/null || true; rm -rf "$sandbox"' EXIT

status=0
TEST_RUNNER_SCRIBE_BASE="$SCRIBE_BASE" TEST_RUNNER_SCRIBE_KEY="$SCRIBE_KEY" \
  TEST_RUNNER_SCRIBE_LOGIN="$SCRIBE_LOGIN" TEST_RUNNER_SCRIBE_PASSWORD="$SCRIBE_PASSWORD" \
  TEST_RUNNER_SCRIBE_AUDIO="$audio" TEST_RUNNER_SCRIBE_FOLDERS="$sandbox" \
  TEST_RUNNER_SCRIBE_FOLDER_MEETINGS="$meetings" TEST_RUNNER_SCRIBE_VOICE="$voice" TEST_RUNNER_SCRIBE_MODEL="$model" \
  xcodebuild test -project "Loculus Scribe.xcodeproj" -scheme "Loculus Scribe" \
  -destination "platform=macOS" -derivedDataPath build -resultBundlePath build/trial.xcresult \
  CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual ${SCRIBE_ONLY:+"-only-testing:Tests/$SCRIBE_ONLY"} >build/trial.log 2>&1 || status=$?
xcrun xcresulttool export attachments --path build/trial.xcresult --output-path build/captures || true
if [ "$status" -ne 0 ]; then
  grep -E "error:|Test Case|\*\* TEST" build/trial.log | tail -40 >&2
  exit "$status"
fi

# The other Mac's file came back whole, and the copy before it is kept.
if [ -z "${SCRIBE_ONLY:-}" ] || [ "${SCRIBE_ONLY:-}" = Sync ]; then
  for variant in fr-light en-dark; do
    shared="$sandbox/icloud-$variant"
    for key in proposer-les-appels enregistrer-tout-seul garder-l-audio icone-barre-des-menus ignored-app; do
      grep -q "$key" "$shared/settings.json" || { echo "setting missing from the shared file: $key ($variant)" >&2; cat "$shared/settings.json" >&2; exit 1; }
    done
    [ -f "$shared/settings.previous.json" ] || { echo "no previous copy ($variant)" >&2; exit 1; }
  done
  echo "== Ok: shared settings =="
fi

# One class alone was asked for: its own result is the answer.
[ -z "${SCRIBE_ONLY:-}" ] || exit 0

# The proof is on the server: the note is there, with the engine's words.
i=0
until curl -sf "$SCRIBE_BASE/mcp" -H "Authorization: Bearer $SCRIBE_KEY" -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"recall","arguments":{"query":"réunion de test"}}}' \
  | grep -q "Bonjour la réunion de test"; do
  i=$((i + 1))
  [ "$i" -le 30 ] || { echo "the note did not arrive" >&2; cat "$sandbox/journal" >&2; exit 1; }
  sleep 1
done
echo "== Ok: the deposited audio arrived as a note =="

# Without a server: one note and its audio, whole, in each folder.
for variant in fr-light fr-dark en-light en-dark; do
  folder="$sandbox/$variant/My notes"
  note="$(find "$folder" -name '*meeting.md')"
  [ -f "$note" ] && grep -q '^# meeting$' "$note" && cmp "$audio" "${note%.md}.wav" || {
    echo "the folder note is missing or its audio differs ($variant)" >&2
    find "$folder" >&2
    exit 1
  }
done
echo "== Ok: the deposited audio is a folder note =="

# The meetings kept here: their words written, their sound gone.
written=0
# Filed by year and month, like every note of a folder.
find "$meetings" -type f -name '*.md' >"$sandbox/written"
while IFS= read -r note; do
  grep -q '^transcription: waiting' "$note" && { echo "without text: $note" >&2; exit 1; }
  grep -qi 'budget' "$note" || { echo "without its words: $note" >&2; cat "$note" >&2; exit 1; }
  written=$((written + 1))
done <"$sandbox/written"
[ "$written" -eq 2 ] || { echo "2 meeting notes expected, $written found" >&2; exit 1; }
[ -z "$(find "$meetings" -type f ! -name '*.md' ! -name '.*')" ] || { echo "an audio file remained" >&2; find "$meetings" >&2; exit 1; }
echo "== Ok: meetings are written on this Mac, their audio deleted =="
