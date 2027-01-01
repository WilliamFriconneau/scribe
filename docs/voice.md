---
title: Voice dictation
---

# Voice dictation

Scribe transcribes your voice on your server. Dictation keys are managed
in the **Transcription** screen (`/voice`), **Dictation keys** ("Clés de dictée") section.

- **Create**: a name, a duration (unlimited, 30 days, 90 days or 1 year) and a
  right. The key starts with `lv_` and is shown only once.
- **Choose the right**:
  - *Dictation only* ("Dictée seule") (default): the key returns the text of what you say. It
    is refused (403, `dictation_only`) for deposit, tracking and settings.
  - *Dictation and note deposit* ("Dictée et dépôt de notes"): it can also deposit a recording
    (`/voice/upload`), which becomes a note, track the account's deposits and
    change transcription settings.
  - In both cases, it does not read your notes and does not manage keys.
- **Change the right**: a button on each key, or
  `POST /voice/keys/{id}/deposit` with `{"deposit": true}` or `false`.
- **Use**: `Authorization: Bearer lv_...` on
  `POST /v1/audio/transcriptions` (OpenAI format).
- **List**: `GET /voice/keys`, with write access to the whole account, like every other key action.
- **Revoke**: Revoke button, on the same page. A revoked or expired key
  is refused immediately.
- The server keeps only the key's fingerprint (SHA-256).
- A key created before this choice keeps what it could do: dictation and
  deposit. The page shows it, and you can restrict it.

The transcription engine is set on the same page. To import keys from another account service: `scribe import-voice-keys --from <database copy>
--owner <account> --dry-run`, then without `--dry-run`.
