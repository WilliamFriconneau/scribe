# Audit of the previous interface

Date: 2026-12-30. Method: a private copy of the live memory was made with the SQLite backup API in a directory with mode 700, the current binary was run on the copy on a spare loopback port in the local single-user mode, and the main screens were captured with Chromium at 1440 and 390 px, dark and light. The copy and the captures stay private and were deleted or kept off the repository. This audit speaks of structure and counts only.

## Facts measured

| Fact | Value |
|---|---|
| Folders (bots) | 55 |
| Open and closed cards | 101 |
| Events in the journal | about 39,000 |
| Tabs in the main pane | 9 in a row (Chat, Memory, Files, Tickets, Laws, Truths, Config, Connections, Terminal), 8 visible on desktop |
| Navigation bars on the first screen | 3 (top bar with Home and Memory switch, tab row, sidebar) |
| Interactive elements under 44 px high on phone | 3 on the first screen |
| Language of the interface text | English labels over French data, document language set to English |

## Findings

1. Two competing navigations. A top switch (Home and Memory) selects between an old memory interface and the bots workspace; the workspace has its own sidebar, tabs and header. The user cannot tell which one owns a folder.
2. Embedded second product. The task board opens inside the pane as a separate page with its own product header and a "full page" link. In token mode the embedded page needs a cookie it does not have and shows a sign-in screen inside the pane.
3. Panel width changes with the tab. Content decides the width, so switching tabs moves the whole layout.
4. Tab strip overload. Nine tabs with counters overflow below about 1,100 px and are cut off on phone; one of them (Connections) is global but shown as if per folder.
5. Tree rows wrap. Long folder names wrap to two lines in the sidebar, which breaks rhythm and makes badges float.
6. Empty states waste the first screen. The first view of the general folder is an empty chat with a one-line placeholder and a link to a tutorial, while the folder holds 34 pending cards.
7. Density and hierarchy. The pane header, the tab row and the embedded header stack three title levels. Padding around the embedded board leaves little room for cards.
8. Pills around long text. Rounded ellipses were drawn around wrapping text in earlier attempts; a pill radius on multi-line text produced a 333 px ellipse.
9. Language. Labels such as Send, Write to this bot, Connected, Open the board full page are English while all data and the tutorial link are French. No switch.
10. Accessibility. Colour roles are saturated lavender on near-black; no visible rule for focus; the language attribute is wrong for the content; small targets on phone.
11. Consistency. Counters appear as pills in some places and plain text in others; buttons come in three styles; the accent is used for decoration (active pills, links, send button, badges).
12. Code concepts everywhere. The code map and git concepts appear in folders unrelated to code.

## Consequences for the redesign

Each finding maps to a rule in the new design: one frame (1, 2), one panel width (3), six tabs and Connections global (4), one-line tree rows with tooltips (5), useful first screen and status pages (6), a three-zone density (7), no pill on wrapping text (8), French first with an English switch (9), WCAG 2.2 AA and 44 px targets on touch (10), a six-colour palette and one accent used only for action, selection and focus (11), code views only where a repository is linked (12).
