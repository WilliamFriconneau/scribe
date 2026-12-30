# Scribe 2: annotated screens

Routes are hash routes of `prototypes/index.html`. Component names refer to design-system.md. The floating Screens button (and the folder menu on a phone) lists them all.

## Frame (all screens)
Components: Sidebar (brand, main menu, search entry, Home, tree, footer links), Content, Header bar, Toasts layer, Dialog layer. Skip link first. Phone: sidebar and content alternate (navigation split view collapsed); bottom bar in a folder.

## S1. Chat with widgets `#/f/scribe/chat`
- Header bar: back (phone), breadcrumb with collapse pattern, bot state (dot plus text), engine chip (opens Config), folder menu.
- Messages: bot messages flat with avatar and trace line; user messages in a 12 px bubble, right aligned, max 85 percent.
- Widgets: table (milestone counts), bar chart (role img with text alternative), approval (list of writes, Refuse, Choose, Approve all), choices (radio group, Confirm), ticket card (source badge, Open todo), form (title, priority, milestone, Create).
- Composer: attach, text area (grows to 160 px), dictate, round send. Suggestion chips scroll horizontally.
- States: typing, approved, refused, created, error banner (above composer).
- Behaviour: Enter sends on desktop, Ctrl Enter always, the log is `role=log`.

## S2. Empty chat and first message `#/f/house/chat`
Status page with the folder icon, a one-line promise, four suggestion chips. Sending anything produces a typing indicator then a reply with widgets chosen from the text (task, summary, law, default choices).

## S3. Home `#/home`
Hello line, approvals group (rows with See), what happened group, Sort group. Phone: a quiet install banner explaining Add to Home Screen for iOS, dismissible and shown once.

## S4. Laws and Truths `#/f/scribe/laws`, `#/f/scribe/truths`
Groups: this folder (rows with edit and delete on hover, always visible on touch, inline add with word counter, dictation button), inherited (collapsible, grouped by source folder with Edit link, lock icon), general scope (collapsed), Sort (legacy notes with split buttons). Empty: status page. Long law: wraps. Legacy note: clamped to 3 lines with tooltip.

## S5. Memory `#/f/scribe/memory`
Filter entry and New note. Subfolders group (count), notes group (title clamp 2, date, tag chip). 8,800-note folder `#/f/journal/memory`: windowed list. Empty, loading `?s=loading`, error `?s=error`.

## S6. Files `#/f/scribe/files`
Toolbar: segmented view (Files, Code map) shown only in a linked folder; Add a file. Scope bar states the perimeter and links to All files. Breadcrumb starts at the folder. Drop zone. Rows draggable to the tree; Move to… menu; preview dialog (image, table, none) with Move and Download. Empty `#/f/house/files`: status page, no code control.

## S7. Code map `#/f/scribe/files?v=code`
Repository chip with source, branch, last commit; blocks sized by lines, three depths. Only in folders linked to a repository.

## S8. Todo
- Native `#/f/projets/todo`: board of four columns or list; New task.
- Git proxy `#/f/scribe/todo`: source chip, Columns switch (State or Milestone), same cards, source icon, write back only when allowed (New ticket disabled and banner otherwise).
- Broken connection `#/f/proje/todo`: danger banner, stale copy, link to Connections.
- Card: title clamp 2, blocked reason clamp 2, meta line on one line (id, priority, milestone, comments, source, assignee). Detail dialog shows everything in full. Density toggle (compact cards) in the filter menu.
- No source: status page with Native todo and Git tickets (or Link a repository).

## S9. Config `#/f/scribe/config`, `#/f/house/config`
Groups: Bot (name, icon), Engine (harness, model, account, effort, install link), MCP servers (switches, add), Code (repository: change, or Link a repository), Tasks (radio rows: native, git tickets, none; git disabled until a repository is linked), Bot writes (ask always, deletions, never), Delete folder. Inherited badge shows the parent.

## S10. Connections `#/connections`
Map with three columns: Sources and tools, Scribe, Clients; plus button per column and a header button. Selecting a node highlights the path and opens a detail panel (status, banner when down or expiring, permissions, clients using it, folders reachable, remove). Phone: two vertical sections.

## S11. Add a source (dialog) and Add a client (dialog)
Three steps with progress bars and the step label. Client: choose, command block, code, waiting then Connected, reach toggles.

## S12. Harnesses and accounts `#/settings/harnesses`
Harness rows (status or Install), accounts rows (status, menu: bind, rename, remove). Install dialog with three steps and a progressbar. Key dialog (masked field, test, folder). Subscription dialog (open page, paste code, connected).

## S13. Settings `#/settings`
Appearance (theme, language), Engines and links, Notifications (switches, quiet hours, per-folder, note about iPhone), Security, About (version, shortcuts).

## S14. All files `#/files`
Global and explicit: banner "View of all files. Each folder only sees its own." Search, groups per folder with the full path and an Open folder link.

## S15. Onboarding `#/onboarding/1`
Four steps, progress bar, Skip, no sidebar.

## S16. Move folder
Drag in the tree (or Move to… sheet). Dialog: Before and After mini trees, law differences, triage promise. After the move: toast with Undo, then the sort proposal in the chat `#/f/scribe/chat?s=triage`.

## S17. Folder icon picker
Dialog: 28 outline icons, six colours, names for screen readers.

## S18. Search Ctrl K
Dialog with combobox, scope toggle, grouped results, empty result state.

## S19. States and hostile data `#/states`
Long folder name, chip, 300 character card title with 400 character blocked reason, address without spaces, table header without spaces, deep breadcrumb, loading, error, offline banner, queued messages with Retry, toast and dialog triggers.

## S20. Design system `#/system`
Colours, type scale, buttons, inputs and states, rows, widgets, kanban, status page.

## S21. Approvals `#/approvals`
One card per request with the full list of writes, Refuse on the left, View in the chat and Approve all on the right. Empty: left-aligned status with a link to Home.

## S22. Custom tab `#/f/health/app:sj`
Name and sandbox chip, Edit with the bot, tab menu, a sandboxed frame with a dashboard (sleep bars, fatigue figure, latest entries). Add flow dialog: security banner, name, six templates.

## S23. Rules from the chat
Rules chip in the chat header, message actions menu, composer law button, law dialog (counter, dated warning).

## S24. Browser
Config group (grant switch, domains, session), grant dialog, profile sign-in dialog with a remote view, Connections detail with profiles and the empty state, chat card with screenshot, address, time, Open, Copy address and the External content marker, refused domain banner.

## Language
French by default; English switch in Settings and the main menu translates every interface string. Sample data stays French.

## S25. Tree `#/tree`
Header with Arbre and Plan toggle, search, demo and reset, assistant palette, canvas with nodes and branch lines, zoom buttons, mini-map, legend (inherited line, own choice, solid and faded badge). Phone: outline by default.

## S26. Assign dialog
Assistant, model, effort, live preview of what changes, Apply. Opens from drag and drop, node menu, key A, or palette pick.

## S27. Veilleur `#/veilleur`, `#/veilleur/pace`
Chat with heartbeat strip and pause-all switch; panel tabs Objectifs and Rythme.

## S28. Import `#/settings/import`
Detected accounts, explanation lines, Import, result with Sign in for subscriptions.

## S29. Config with inheritance
Group headers carry the inheritance marker; the engine group shows assistant, model, account, effort and the daily budget.
