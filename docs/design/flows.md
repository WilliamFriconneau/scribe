# Scribe 2: flows

Each flow lists the steps, the screens of the prototype that show it, error and empty cases, and the keyboard path. Prototype routes are relative to `prototypes/index.html`.

## F1. Ask a folder's bot
1. Select a folder in the tree (`#/f/scribe/chat`). Empty folder: status page with four suggestion chips (`#/f/house/chat`).
2. Type, press Enter (desktop) or the round send button. Ctrl Enter always sends. Shift Enter adds a line.
3. A typing indicator appears; the reply can contain widgets. The trace line says what the bot read.
4. Dictation (microphone) fills the field; attach opens photo, file, note.
Errors: engine unavailable shows a banner above the composer with Retry; the unsent text stays in the field and in local storage.

## F2. Laws and truths
1. Open the Laws tab. Sections: this folder (editable), inherited from parents (grouped by folder, read only, edit link goes to the owner folder), general scope (collapsed), Sort (legacy notes).
2. Add a law inline. The counter shows words out of 20. Over 20 words: danger text and disabled button. A line that looks dated (month name, "before", "once") shows "This depends on a date. A task fits better."
3. Edit inline: the row turns into an entry with Save and Cancel; Enter saves, Escape cancels.
4. Sort: each legacy note has a split button. Main action depends on the note: dated notes propose Create a task. Menu: law, truth, task, keep as a note. A toast with Undo follows.
Empty: status page "No laws".

## F3. Todo
1. Open the Todo tab. Native folder: board columns To do, In progress, Blocked, Done. Git folder: same board, plus a source badge, a Columns switch (State or Milestone) and a read-only banner when the connection cannot write.
2. Switch board and list with the linked buttons. Drag a card to another column (desktop). On phone the board scrolls by column with snap; the card detail has a State field.
3. Open a card: full title, blocked reason in full, comments, Take it, State.
4. Cases: no source (choose Native or Git tickets), empty native, empty git, repository connection missing (danger banner, stale copy, link to Connections), loading skeleton, error with Retry.

## F4. Find a note
Ctrl K opens search from anywhere. Groups: Folders, Notes, Files, Tasks, Laws. Scope toggle: Everywhere or This folder. Arrows move, Enter opens, Escape closes. Phone: search icon in the Home bar and the More sheet.

## F5. Add a file
Files tab, drop files on the drop zone or press Add a file (photo, file, new subfolder). Phone: share a file from another app, choose the destination folder, the inbox folder is the default. Preview opens in a dialog with Move to… and Download. Move by dragging a row onto a folder of the tree, or by Move to… (the only way on phone).

## F6. Reorganise folders
1. Drag a folder row in the tree: a line shows before or after, an outline shows inside. Keyboard: Alt Up or Down opens Move to…. Phone: long press, Move to….
2. A dialog shows Before and After mini trees and the effect on laws (lost, gained). A move into a descendant is refused with a toast.
3. Confirm. A toast with Undo appears. The folder's bot posts a sort proposal in its chat (`#/f/scribe/chat?s=triage`): keep, lose, turn into a task. Everything is optional.

## F7. Connect Claude Code to my memory so it reaches my mail
1. Connections, plus next to Clients, Claude Code.
2. Copy the command (the code block is selectable) and run it. Enter the pairing code if asked. The dialog waits and turns to Connected.
3. Tick the sources the client may reach (Mail ticked). Select the client in the map to see the highlighted path Mail, Scribe, Claude Code.
Failure: the node shows a danger dot; the detail panel says what failed and offers Retry.

## F8. Add an MCP server
Connections, plus next to Sources. Step 1 choose (mail, calendar, GitHub, home automation, other server). Step 2 connect (address, key, account sign-in or none with a warning). Step 3 allow tools (read tools on, write tools off by default and marked as needing approval) and choose the folders concerned. Done toast.

## F9. Install a harness, add a key, bind it to a folder
Settings, Harnesses and accounts. Install: three steps with progress (download, signature check, ready); nothing runs before approval. Add an account: a key (paste, test, choose the folder, inherited by subfolders) or a subscription (open the page, paste the code, connected). Folder Config shows the same choices in a select with an Add an account entry.

## F10. See what bots did and approve their writes
Home lists approvals with age and folder. In the chat the approval widget lists each write; Approve all, Choose, Refuse. Approved or refused state replaces the buttons and offers Undo. Settings controls notifications and quiet hours. Config sets when the bot must ask: always, deletions only, never.

## F11. First run
Four steps (`#/onboarding/1` to `4`): welcome with three promises, choose an engine and paste a key, name the first folder and pick its icon, ask the first question. Skip is always available.
