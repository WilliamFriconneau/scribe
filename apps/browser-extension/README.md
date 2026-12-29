# Browser extension: meetings

Reports when a **Google Meet, Microsoft Teams or Zoom** meeting (in the browser) starts, continues or ends,
with its title. Safari first, then Chrome; Firefox later.

**Status: detection only.** Nothing is sent to the Mac app yet: messages stay in memory in
the extension, and its console logs the start and end, without the title.

## What is read, and nothing else

- the presence of the button to leave the call;
- the meeting title (never a meeting code, a link or an address; Zoom's default title,
  which names the host, is ignored).

Never the participants, the chat or the subtitles. Nothing is clicked or modified on the page.
The extension requests no permission (`permissions`): it acts only on the sites listed in
`manifest.json`. Those sites remain fully readable by an extension that acts on them: the limit above
holds through the code, which is short and public, and through testing.

Message prepared for the app: `version, browser, service, event` (`start`, `still`, `end`), `title, call`
(random call number).

## Testing

```sh
cd scripts/e2e && npm ci && npx playwright install chromium webkit && node meetings.mjs
```

The pages are **fictional**: the selectors have not been tried on the real Meet, Teams and Zoom pages.
WebKit (the Safari engine) replays the page scripts, not the extension installed in Safari.
