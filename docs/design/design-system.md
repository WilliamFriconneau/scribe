# Scribe 2: design system

Identity in one sentence: a scribe's desk, graphite ink on cold paper, quiet and exact, where colour is spent only on what you can act on.

What makes it specific to this product: the interface is a desk for memory, so it uses writing rhythm (boxed lists that read like ruled lines, one-line rows, short bullets) instead of dashboards, and it avoids the usual signals of generated design (no purple, no gradients, no cream and terracotta, no glow, no accent bars, no emoji as markers).

Language reference: the GNOME Human Interface Guidelines and libadwaita, translated to a web app. See section 9 for what was adopted and what was left out.

## 1. Colour

Six named colours per theme. Everything else is derived with `color-mix`. One restrained accent, a desaturated ink blue (hue near 215). Chosen because it reads as ink, is far from violet, orange-red, acid green and yellow, keeps good contrast on both a cold light ground and a graphite dark ground, and stays distinguishable from the semantic colours. Semantic colours are separate and are used as small dots, icons or text on neutral surfaces, never as fills of decoration.

| Token | Role | Light | Dark |
|---|---|---|---|
| `--ground` | Window, sidebar, header bars, recessed columns | `#eceff2` | `#1d2227` |
| `--view` | Content, cards, boxed lists | `#ffffff` | `#161a1e` |
| `--line` | Hairlines | `#d3d9df` | `#2b3239` |
| `--ink` | Text | `#1a2027` | `#e6e9ed` |
| `--ink-2` | Secondary text and icons | `#4a5766` | `#a9b3bd` |
| `--accent` | Suggested action, selection, focus | `#2d5686` | `#8aaad0` |
| `--on-accent` | Text on the accent | `#ffffff` | `#0f151c` |
| `--ok`, `--warn`, `--danger` | Semantic | `#276a41`, `#7a5100`, `#a52f35` | `#7bbd95`, `#d2a85a`, `#e38d8d` |

Only two grey surfaces exist per theme, with clear roles: ground (chrome and recessed areas) and view (content). Header bars, columns and widget headers use ground; there is no third grey.

hover (6 or 7 percent ink), pressed (10 or 12 percent ink), selected row (10 or 16 percent accent), edge for input borders and switch tracks (75 percent of ink-2 over view). The dark theme is designed on its own (graphite, near-neutral, lower surface for content than for chrome as in Adwaita dark), not inverted. Status is never colour alone: a shape (check circle, triangle, cross circle, refresh) or a dot next to neutral text; bare dots are only decoration next to a visible label. Charts: four series that differ strongly in lightness (light theme `#1f3f66`, `#4f86b8`, `#6f7d8b`, `#1f7a74`; dark theme `#d3e0f0`, `#8aaad0`, `#5a7da6`, `#c9b27a`), every series at 3:1 or more on the view, plus direct value labels and a text alternative. They are not claimed to be colour-blind safe by hue: the lightness spread and the labels carry the meaning.

Contrast is computed by `prototypes/checks/contrast.py` (WCAG 2.2 relative luminance, https://www.w3.org/TR/WCAG22/#dfn-relative-luminance) for text, secondary text, accent and semantic colours on every surface state (rest, hover, pressed, selected) over both ground and view, plus buttons, input and switch boundaries, focus rings and chart series. 118 pairs, all pass. The script exits non-zero on a failure and runs inside the acceptance checks.

| Theme | Pair | Foreground | Background | Ratio | Needs | Result |
|---|---|---|---|---|---|---|
| light | ink on ground rest | `#1a2027` | `#eceff2` | 14.22 | 4.5 | pass |
| light | ink2 on ground rest | `#4a5766` | `#eceff2` | 6.39 | 4.5 | pass |
| light | accent on ground rest | `#2d5686` | `#eceff2` | 6.53 | 4.5 | pass |
| light | ok on ground rest | `#276a41` | `#eceff2` | 5.64 | 4.5 | pass |
| light | warn on ground rest | `#7a5100` | `#eceff2` | 6.06 | 4.5 | pass |
| light | danger on ground rest | `#a52f35` | `#eceff2` | 5.95 | 4.5 | pass |
| light | ink on ground hover | `#1a2027` | `#dfe3e6` | 12.71 | 4.5 | pass |
| light | ink2 on ground hover | `#4a5766` | `#dfe3e6` | 5.72 | 4.5 | pass |
| light | accent on ground hover | `#2d5686` | `#dfe3e6` | 5.84 | 4.5 | pass |
| light | ok on ground hover | `#276a41` | `#dfe3e6` | 5.05 | 4.5 | pass |
| light | warn on ground hover | `#7a5100` | `#dfe3e6` | 5.41 | 4.5 | pass |
| light | danger on ground hover | `#a52f35` | `#dfe3e6` | 5.32 | 4.5 | pass |
| light | ink on ground pressed | `#1a2027` | `#d7dade` | 11.70 | 4.5 | pass |
| light | ink2 on ground pressed | `#4a5766` | `#d7dade` | 5.26 | 4.5 | pass |
| light | accent on ground pressed | `#2d5686` | `#d7dade` | 5.37 | 4.5 | pass |
| light | ok on ground pressed | `#276a41` | `#d7dade` | 4.64 | 4.5 | pass |
| light | warn on ground pressed | `#7a5100` | `#d7dade` | 4.98 | 4.5 | pass |
| light | danger on ground pressed | `#a52f35` | `#d7dade` | 4.90 | 4.5 | pass |
| light | ink on ground selected | `#1a2027` | `#d9e0e7` | 12.32 | 4.5 | pass |
| light | ink2 on ground selected | `#4a5766` | `#d9e0e7` | 5.54 | 4.5 | pass |
| light | accent on ground selected | `#2d5686` | `#d9e0e7` | 5.66 | 4.5 | pass |
| light | ok on ground selected | `#276a41` | `#d9e0e7` | 4.89 | 4.5 | pass |
| light | warn on ground selected | `#7a5100` | `#d9e0e7` | 5.25 | 4.5 | pass |
| light | danger on ground selected | `#a52f35` | `#d9e0e7` | 5.16 | 4.5 | pass |
| light | ink on view rest | `#1a2027` | `#ffffff` | 16.41 | 4.5 | pass |
| light | ink2 on view rest | `#4a5766` | `#ffffff` | 7.38 | 4.5 | pass |
| light | accent on view rest | `#2d5686` | `#ffffff` | 7.54 | 4.5 | pass |
| light | ok on view rest | `#276a41` | `#ffffff` | 6.51 | 4.5 | pass |
| light | warn on view rest | `#7a5100` | `#ffffff` | 6.99 | 4.5 | pass |
| light | danger on view rest | `#a52f35` | `#ffffff` | 6.87 | 4.5 | pass |
| light | ink on view hover | `#1a2027` | `#f1f2f2` | 14.63 | 4.5 | pass |
| light | ink2 on view hover | `#4a5766` | `#f1f2f2` | 6.58 | 4.5 | pass |
| light | accent on view hover | `#2d5686` | `#f1f2f2` | 6.72 | 4.5 | pass |
| light | ok on view hover | `#276a41` | `#f1f2f2` | 5.81 | 4.5 | pass |
| light | warn on view hover | `#7a5100` | `#f1f2f2` | 6.23 | 4.5 | pass |
| light | danger on view hover | `#a52f35` | `#f1f2f2` | 6.12 | 4.5 | pass |
| light | ink on view pressed | `#1a2027` | `#e8e9e9` | 13.49 | 4.5 | pass |
| light | ink2 on view pressed | `#4a5766` | `#e8e9e9` | 6.07 | 4.5 | pass |
| light | accent on view pressed | `#2d5686` | `#e8e9e9` | 6.19 | 4.5 | pass |
| light | ok on view pressed | `#276a41` | `#e8e9e9` | 5.35 | 4.5 | pass |
| light | warn on view pressed | `#7a5100` | `#e8e9e9` | 5.75 | 4.5 | pass |
| light | danger on view pressed | `#a52f35` | `#e8e9e9` | 5.65 | 4.5 | pass |
| light | ink on view selected | `#1a2027` | `#eaeef3` | 14.08 | 4.5 | pass |
| light | ink2 on view selected | `#4a5766` | `#eaeef3` | 6.33 | 4.5 | pass |
| light | accent on view selected | `#2d5686` | `#eaeef3` | 6.47 | 4.5 | pass |
| light | ok on view selected | `#276a41` | `#eaeef3` | 5.59 | 4.5 | pass |
| light | warn on view selected | `#7a5100` | `#eaeef3` | 6.00 | 4.5 | pass |
| light | danger on view selected | `#a52f35` | `#eaeef3` | 5.89 | 4.5 | pass |
| light | on-accent on accent (suggested button) | `#ffffff` | `#2d5686` | 7.54 | 4.5 | pass |
| light | on-danger on danger (destructive button) | `#ffffff` | `#a52f35` | 6.87 | 4.5 | pass |
| light | edge (input border, switch track) on view | `#77818c` | `#ffffff` | 3.96 | 3.0 | pass |
| light | accent focus ring on view | `#2d5686` | `#ffffff` | 7.54 | 3.0 | pass |
| light | edge (input border, switch track) on ground | `#77818c` | `#eceff2` | 3.43 | 3.0 | pass |
| light | accent focus ring on ground | `#2d5686` | `#eceff2` | 6.53 | 3.0 | pass |
| light | switch thumb on accent track | `#ffffff` | `#2d5686` | 7.54 | 3.0 | pass |
| light | chart series 1 on view | `#1f3f66` | `#ffffff` | 10.71 | 3.0 | pass |
| light | chart series 2 on view | `#4f86b8` | `#ffffff` | 3.86 | 3.0 | pass |
| light | chart series 3 on view | `#6f7d8b` | `#ffffff` | 4.22 | 3.0 | pass |
| light | chart series 4 on view | `#1f7a74` | `#ffffff` | 5.13 | 3.0 | pass |
| dark | ink on ground rest | `#e6e9ed` | `#1d2227` | 13.16 | 4.5 | pass |
| dark | ink2 on ground rest | `#a9b3bd` | `#1d2227` | 7.53 | 4.5 | pass |
| dark | accent on ground rest | `#8aaad0` | `#1d2227` | 6.67 | 4.5 | pass |
| dark | ok on ground rest | `#7bbd95` | `#1d2227` | 7.29 | 4.5 | pass |
| dark | warn on ground rest | `#d2a85a` | `#1d2227` | 7.24 | 4.5 | pass |
| dark | danger on ground rest | `#e38d8d` | `#1d2227` | 6.46 | 4.5 | pass |
| dark | ink on ground hover | `#e6e9ed` | `#2b3035` | 10.93 | 4.5 | pass |
| dark | ink2 on ground hover | `#a9b3bd` | `#2b3035` | 6.26 | 4.5 | pass |
| dark | accent on ground hover | `#8aaad0` | `#2b3035` | 5.54 | 4.5 | pass |
| dark | ok on ground hover | `#7bbd95` | `#2b3035` | 6.06 | 4.5 | pass |
| dark | warn on ground hover | `#d2a85a` | `#2b3035` | 6.02 | 4.5 | pass |
| dark | danger on ground hover | `#e38d8d` | `#2b3035` | 5.37 | 4.5 | pass |
| dark | ink on ground pressed | `#e6e9ed` | `#353a3f` | 9.43 | 4.5 | pass |
| dark | ink2 on ground pressed | `#a9b3bd` | `#353a3f` | 5.40 | 4.5 | pass |
| dark | accent on ground pressed | `#8aaad0` | `#353a3f` | 4.78 | 4.5 | pass |
| dark | ok on ground pressed | `#7bbd95` | `#353a3f` | 5.23 | 4.5 | pass |
| dark | warn on ground pressed | `#d2a85a` | `#353a3f` | 5.19 | 4.5 | pass |
| dark | danger on ground pressed | `#e38d8d` | `#353a3f` | 4.63 | 4.5 | pass |
| dark | ink on ground selected | `#e6e9ed` | `#2e3842` | 9.79 | 4.5 | pass |
| dark | ink2 on ground selected | `#a9b3bd` | `#2e3842` | 5.61 | 4.5 | pass |
| dark | accent on ground selected | `#8aaad0` | `#2e3842` | 4.97 | 4.5 | pass |
| dark | ok on ground selected | `#7bbd95` | `#2e3842` | 5.43 | 4.5 | pass |
| dark | warn on ground selected | `#d2a85a` | `#2e3842` | 5.39 | 4.5 | pass |
| dark | danger on ground selected | `#e38d8d` | `#2e3842` | 4.81 | 4.5 | pass |
| dark | ink on view rest | `#e6e9ed` | `#161a1e` | 14.36 | 4.5 | pass |
| dark | ink2 on view rest | `#a9b3bd` | `#161a1e` | 8.22 | 4.5 | pass |
| dark | accent on view rest | `#8aaad0` | `#161a1e` | 7.28 | 4.5 | pass |
| dark | ok on view rest | `#7bbd95` | `#161a1e` | 7.96 | 4.5 | pass |
| dark | warn on view rest | `#d2a85a` | `#161a1e` | 7.90 | 4.5 | pass |
| dark | danger on view rest | `#e38d8d` | `#161a1e` | 7.05 | 4.5 | pass |
| dark | ink on view hover | `#e6e9ed` | `#25282c` | 12.16 | 4.5 | pass |
| dark | ink2 on view hover | `#a9b3bd` | `#25282c` | 6.96 | 4.5 | pass |
| dark | accent on view hover | `#8aaad0` | `#25282c` | 6.16 | 4.5 | pass |
| dark | ok on view hover | `#7bbd95` | `#25282c` | 6.74 | 4.5 | pass |
| dark | warn on view hover | `#d2a85a` | `#25282c` | 6.69 | 4.5 | pass |
| dark | danger on view hover | `#e38d8d` | `#25282c` | 5.96 | 4.5 | pass |
| dark | ink on view pressed | `#e6e9ed` | `#2f3337` | 10.45 | 4.5 | pass |
| dark | ink2 on view pressed | `#a9b3bd` | `#2f3337` | 5.98 | 4.5 | pass |
| dark | accent on view pressed | `#8aaad0` | `#2f3337` | 5.30 | 4.5 | pass |
| dark | ok on view pressed | `#7bbd95` | `#2f3337` | 5.79 | 4.5 | pass |
| dark | warn on view pressed | `#d2a85a` | `#2f3337` | 5.75 | 4.5 | pass |
| dark | danger on view pressed | `#e38d8d` | `#2f3337` | 5.13 | 4.5 | pass |
| dark | ink on view selected | `#e6e9ed` | `#29313a` | 10.81 | 4.5 | pass |
| dark | ink2 on view selected | `#a9b3bd` | `#29313a` | 6.19 | 4.5 | pass |
| dark | accent on view selected | `#8aaad0` | `#29313a` | 5.48 | 4.5 | pass |
| dark | ok on view selected | `#7bbd95` | `#29313a` | 5.99 | 4.5 | pass |
| dark | warn on view selected | `#d2a85a` | `#29313a` | 5.95 | 4.5 | pass |
| dark | danger on view selected | `#e38d8d` | `#29313a` | 5.31 | 4.5 | pass |
| dark | on-accent on accent (suggested button) | `#0f151c` | `#8aaad0` | 7.64 | 4.5 | pass |
| dark | on-danger on danger (destructive button) | `#1a0c0d` | `#e38d8d` | 7.68 | 4.5 | pass |
| dark | edge (input border, switch track) on view | `#848d95` | `#161a1e` | 5.18 | 3.0 | pass |
| dark | accent focus ring on view | `#8aaad0` | `#161a1e` | 7.28 | 3.0 | pass |
| dark | edge (input border, switch track) on ground | `#848d95` | `#1d2227` | 4.75 | 3.0 | pass |
| dark | accent focus ring on ground | `#8aaad0` | `#1d2227` | 6.67 | 3.0 | pass |
| dark | switch thumb on accent track | `#0f151c` | `#8aaad0` | 7.64 | 3.0 | pass |
| dark | chart series 1 on view | `#d3e0f0` | `#161a1e` | 13.07 | 3.0 | pass |
| dark | chart series 2 on view | `#8aaad0` | `#161a1e` | 7.28 | 3.0 | pass |
| dark | chart series 3 on view | `#5a7da6` | `#161a1e` | 4.10 | 3.0 | pass |
| dark | chart series 4 on view | `#c9b27a` | `#161a1e` | 8.44 | 3.0 | pass |

Hairlines (`--line`) are decorative separators and are not relied on to identify a control. Controls with a boundary use `--edge`. With the high contrast preference, `--line` and `--ink-2` are raised (`prefers-contrast: more`).

## 2. Typography

Geist (SIL OFL, already vendored with the product) for all text, with the fallback stack `system-ui, -apple-system, "Segoe UI", Helvetica, Arial`. Code and keys use `ui-monospace, "SF Mono", Menlo, Consolas, monospace`. Tabular figures (`font-feature-settings: "tnum"`) for counts, dates, sizes, ids and table numbers. Comfortable line length: chat and pages are capped at 760 and 720 px.

Mapping to the Adwaita scale:

| Adwaita style | Token | Size, weight |
|---|---|---|
| title-1 | `.title-1` | 28, 700 (onboarding, home greeting uses title-2) |
| title-2 | `.title-2` | 22, 700 |
| title-3 | `.title-3` | 18, 650 (status pages, dialog content titles) |
| title-4 | `.title-4` | 16, 650 (header bar titles on phone, dialog titles) |
| heading | `.heading` | 15, 650 (group titles) |
| body | default | 14, 400, line height 1.5 |
| caption | `.caption` | 12, 400, secondary colour |
| monospace | `.mono`, `.code` | 13 |

All sizes are in rem so system text size and browser zoom apply. Desktop body is 0.875rem (14 px), phone and any touch device 1rem (16 px, also prevents iOS input zoom), caption 0.8125rem desktop and 0.875rem on touch. No text below 0.75rem. Tabular figures for digits.

## 3. Space, radius, elevation, motion

- Grid of 12 px with a half step: 3, 6, 12, 18, 24, 36 (`--g0` to `--g5`). Header bars are 48 px (52 on touch).
- Radii: 6 px for controls, cards inside columns, chips, inputs; 12 px for boxed lists, widgets, dialogs and columns. Circles only for icon buttons, avatars, dots and switches. Never a large radius or a pill on anything that can wrap.
- Elevation: hairlines and small lightness steps. Shadows only for floating layers (popover, toast, dialog, drawer).
- Motion: 140 ms ease-out for hover and state changes, 200 ms for drawers, toasts and sheets. No parallax, no bounce. `prefers-reduced-motion: reduce` sets all durations to near zero and stops shimmer and pulse.

## 4. Components and states

Every component below exists in the prototype (`#/system`, `#/states`) with the listed states.

| Component | Class | States |
|---|---|---|
| Button: default, flat, suggested, destructive, icon, circular, split, linked group | `.btn` | rest, hover, pressed, focus-visible, disabled, pending (spinner, no layout shift) |
| Entry, text area, select, search entry | `.entry` | rest, focus, invalid (with message), disabled |
| Switch | `.switch` role switch | off, on, focus, disabled |
| Chip (one line, ellipsis) | `.chip`, `.chip.outline` | rest, as button, hover |
| Status (dot plus neutral text) | `.status` | ok, warn, danger, busy (pulse), neutral |
| Badge (count, one to three characters) | `.badge`, `.badge.accent` | rest, accent |
| Header bar | `.hb` | with back, title and subtitle, end actions |
| Boxed list and row (prefix, title, subtitle, suffix) | `.boxed`, `.row` | rest, activatable hover and pressed, focus, with row actions on hover (always visible on touch) |
| Preference group | `.group` | with header, description, link |
| Tree item (icon, name, bot badge) | `.trow` | rest, hover, selected, focus, drop inside, drop before, drop after, dragging, expanded and collapsed |
| Tabs (view switcher) | `.tab` role tab | rest, hover, selected, with badge; icons only below a width |
| Bottom bar (phone) | `.tabbar` | selected, badge |
| Chat message (bot, user) | `.m` | with trace line, typing, error |
| Widgets: choices, approval, ticket card, table, chart, form | `.widget` | open, approved, refused, noted, created |
| Ticket card | `.card` | rest, hover, dragging, blocked, compact |
| Kanban column | `.col` | rest, drop target |
| Banner | `.banner` | info, warn, danger, inline |
| Toast | `.toast` | with Undo, closing |
| Status page | `.status-page` | empty, error, loading replaced by skeleton |
| Skeleton | `.skeleton` | shimmer |
| Dialog, bottom sheet | `.dialog` | multi-step, with footer; phone: sheet from the bottom |
| Popover menu | `.popover` | arrows, Escape, danger item |
| Tooltip | `.tooltip` | on hover after 450 ms and on focus |
| Splitter | `.splitter` role separator | rest, hover, drag, focus |
| Graph node | `.gnode` | rest, selected, status dot, add (dashed) |
| Code map block | `.cm` | three depths |

Splitter specification (same as the earlier branch): `role=separator`, `aria-orientation=vertical`, `tabindex=0`, `aria-valuemin=340`, `aria-valuemax=720`, `aria-valuenow`. Pointer drag with capture; arrows change by 16 px; Home and End jump to the limits; double click resets to 460; the width is clamped, persisted in local storage and applied to every tab and every reload.

## 5. Rules for long text

| Context | Rule |
|---|---|
| Tree row, chip, badge, tab, breadcrumb item, toast | One line, ellipsis, full text in a tooltip (`data-tip`) and in the detail |
| Card title, row title, blocked reason | Clamp to 2 lines (3 for legacy notes), `overflow-wrap: anywhere`, full text in a tooltip and in the detail dialog |
| Table header | One line, ellipsis, tooltip; cells wrap anywhere; the table scrolls inside its own container |
| Unbreakable strings (addresses, ids) | `overflow-wrap: anywhere` |
| Breadcrumb | Collapse pattern for depth above three: first item, an ellipsis menu with the middle items, the last two. Below 250 px of available width: the ellipsis menu (all ancestors), the parent and the last item. Below 170 px: the ellipsis menu and the last item |
| Tabs | Never wrap. Six fixed tabs plus the custom tabs, then a plus button outside the scroller. From 440 px of panel width: text only, every label visible. Below 440 px: icons only, the selected tab shows its label; below 390 px: icons only. Tooltip on each. Overflow scrolls horizontally inside the strip |
| Chips and pills | A pill radius is forbidden on anything that can wrap. Chips are single line |
| Lists with 8,800 items | Windowed rendering (only visible rows plus a margin) with fixed row height |

## 6. Phone behaviour

See [pwa-mobile.md](pwa-mobile.md). Summary: navigation split view collapsed (tree full screen, back button), bottom bar with Discussion, Memory, Todo, Laws, More; a round primary action above the bar; long press instead of right click; Move to… instead of drag and drop; 44 px targets; the composer stays above the keyboard.

## 7. Accessibility

See [accessibility.md](accessibility.md).

## 8. Keyboard shortcuts

Ctrl K search, Ctrl N new folder, F10 main menu, Shift F10 folder menu, arrows in trees, lists and tab strips, Alt Up and Alt Down move a folder, F2 rename, Ctrl Enter send, Escape closes the top layer.

## 9. libadwaita patterns: adopted and left out

Sources (institutional documentation of the GNOME project; consulted by name, to be re-verified at implementation time, last known state 2026):

- GNOME Human Interface Guidelines: https://developer.gnome.org/hig/
- libadwaita documentation: https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/ (pages on AdwNavigationSplitView, AdwHeaderBar, AdwPreferencesGroup and boxed lists, AdwViewSwitcher and AdwViewSwitcherBar, AdwBanner, AdwToast, AdwStatusPage, AdwDialog and AdwBottomSheet, AdwSplitButton, style classes, named colors, adaptive layouts)

| Pattern | Decision | Reason |
|---|---|---|
| Navigation split view (sidebar, content, optional inspector, back button when collapsed) | Adopted | Matches folder tree, chat, folder panel and the phone drill-down |
| Header bar per pane, flat buttons | Adopted | One title and a few actions per pane |
| Boxed lists in preference groups | Adopted | Config, Connections details, Harnesses and accounts, Laws and Truths rows |
| View switcher, bottom bar on phone | Adopted, with a More sheet | Six tabs do not fit a phone bar |
| Banner | Adopted | Persistent state: offline, connection broken, read only |
| Toast with Undo | Adopted, single line with ellipsis (radius 12, not a pill) | Undo for moves, deletions, promotions |
| Status page | Adopted | Empty states: icon, short title, one sentence, one primary action |
| Dialog and bottom sheet | Adopted | Dialogs on desktop, sheets on phone |
| Suggested and destructive styles, flat and circular buttons, split button | Adopted | Primary action per screen is the one accent fill |
| Search entry in the header | Partly: a search button opens a palette with Ctrl K | Global search with groups is needed |
| Popover menus | Adopted | Folder, file and account menus |
| Symbolic outline icons, one stroke width | Adopted: own drawn set at 16 px, stroke 2 on a 24 grid | Licences of existing sets differ, none copied |
| Accent colour model | Adopted: one accent, semantic colours apart | |
| Window, view, headerbar, card surfaces | Adopted structure, own hue values (cool slate, no violet) | Owner request |
| Type scale | Mapped onto Geist | |
| 44 px touch targets, reduced motion, high contrast | Adopted | |
| Tab overview, tab pages, split views nested more than one level | Left out | No multi-document model |
| Primary menu with About dialog | Left out | A main menu with theme, language and shortcuts is enough |
| Rounded window corners and window shadows | Left out | The page is not a window |
| Toast timeouts of 3 s | Changed to 6 s | Longer to read and reach Undo |
| Adwaita fonts and icon names | Left out | Geist and an own icon set |

## 10. Review pass additions (2026-12-30)

- Switch: 52 by 44 px hit box on touch, a 44 by 26 track drawn at 75 percent of ink-2 over the view (3:1 or more in both themes), thumb in the view colour off and in the on-accent colour on, so the on state also passes 3:1.
- Forced colours (`@media (forced-colors: active)`): borders on buttons, entries, cards and widgets; selected tabs, rows, choices and pressed toggles get a Highlight fill; switch tracks and dots keep system colours; focus ring 3 px Highlight.
- Targets: 44 by 44 px on touch and below 720 px (rows, buttons, tabs, bar buttons, switches, text links in headers get a 44 px line); 24 px minimum on desktop including the tree chevron (24 by 34).
- Names: every select has an accessible name; radio groups use `aria-checked` only, never `aria-pressed`; toggle buttons use `aria-pressed` only when they are real toggles; scrollable regions (panel body, chat log, board, windowed list) are focusable.
- 400 percent zoom: below 420 px of height the bottom bar and the suggestion chips are hidden and header bars shrink, so the thread keeps most of the screen.
- Tree icons are semantic: one icon per kind of folder (area, folder, code folder linked to a repository, assistants area). The owner can pick a custom icon and a quiet tint per folder; counters are neutral.
- Empty states are left aligned, with a 32 px icon, one sentence and a concrete next action.
- No gradients anywhere (skeletons pulse, radios use an inset ring).

## 11. Tree view components (2026-12-30)

| Component | Class | Notes |
|---|---|---|
| Tree node | `.tnode` | 244 by 76 px: icon, name, state (shape plus text), engine badge, counts, fold button; states rest, hover, selected, search hit, drop target |
| Engine badge | `.eng.solid`, `.eng.faded` | Solid accent when set on the folder, faded italic with outline when inherited; tooltip names the source |
| Branch line | `.tv-edges path.in`, `.ov` | Orthogonal; thin grey with arrow for inherited, thick accent for override |
| Palette chip | `.pal` | Draggable, also a button (keyboard and touch) |
| Mini-map | `.tv-mini` | Click recentres; accent rects are overrides |
| Heartbeat strip | `.hbeat` | Shape plus text, last tick |
| Inheritance marker | chip plus flat button | "Hérité de X" with Override, or "Défini ici" with Back to inherited |

Bot states are shown as shape plus text: check circle (idle), refresh (running), clock (waiting for you), cross circle (stuck), stop (paused). Zoom range 0.3 to 1.6. The diagram is a visual layer: the outline view is the accessible, keyboard-complete equivalent.
