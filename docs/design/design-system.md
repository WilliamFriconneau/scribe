# Scribe 2: design system

Identity in one sentence: a scribe's desk, graphite ink on cold paper, quiet and exact, where colour is spent only on what you can act on.

What makes it specific to this product: the interface is a desk for memory, so it uses writing rhythm (boxed lists that read like ruled lines, one-line rows, short bullets) instead of dashboards, and it avoids the usual signals of generated design (no purple, no gradients, no cream and terracotta, no glow, no accent bars, no emoji as markers).

Language reference: the GNOME Human Interface Guidelines and libadwaita, translated to a web app. See section 9 for what was adopted and what was left out.

## 1. Colour

Six named colours per theme. Everything else is derived with `color-mix`. One restrained accent, a desaturated ink blue (hue near 215). Chosen because it reads as ink, is far from violet, orange-red, acid green and yellow, keeps good contrast on both a cold light ground and a graphite dark ground, and stays distinguishable from the semantic colours. Semantic colours are separate and are used as small dots, icons or text on neutral surfaces, never as fills of decoration.

| Token | Role | Light | Dark |
|---|---|---|---|
| `--ground` | Window and sidebar | `#eceff2` | `#1d2227` |
| `--view` | Content, cards, boxed lists | `#ffffff` | `#161a1e` |
| `--line` | Hairlines | `#d3d9df` | `#2b3239` |
| `--ink` | Text | `#1a2027` | `#e6e9ed` |
| `--ink-2` | Secondary text and icons | `#536070` | `#9aa5b0` |
| `--accent` | Suggested action, selection, focus | `#2d5686` | `#8aaad0` |
| `--on-accent` | Text on the accent | `#ffffff` | `#0f151c` |
| `--ok`, `--warn`, `--danger` | Semantic | `#2c7548`, `#8a5a00`, `#b0343a` | `#7bbd95`, `#d2a85a`, `#e38d8d` |

Derived: header bar (ground mixed with 6 or 10 percent ink), hover (6 or 7 percent ink), pressed, selected row (13 or 20 percent accent), well (view mixed with 4 or 5 percent ink), edge for input borders (75 percent of ink-2 over view). The dark theme is designed on its own (graphite, near-neutral, lower surface for content than for chrome as in Adwaita dark), not inverted. Status chips are a dot plus neutral text. Charts use four series colours from the same blue family plus one teal and one sand in dark, chosen to differ in lightness as well as in hue.

Contrast, computed by `prototypes/checks/contrast.py` with the WCAG 2.2 relative luminance formula (https://www.w3.org/TR/WCAG22/#dfn-relative-luminance). Every text and control pair passes AA (4.5:1 for text, 3:1 for input boundaries and focus rings). The header bar, well and selected row backgrounds are the derived mixes listed above.

| Theme | Pair | Foreground | Background | Ratio | Needs | Result |
|---|---|---|---|---|---|---|
| light | ink on view | `#1a2027` | `#ffffff` | 16.41 | 4.5 | pass |
| light | ink on ground | `#1a2027` | `#eceff2` | 14.22 | 4.5 | pass |
| light | ink on header bar | `#1a2027` | `#dfe3e6` | 12.71 | 4.5 | pass |
| light | ink-2 on view | `#536070` | `#ffffff` | 6.41 | 4.5 | pass |
| light | ink-2 on ground | `#536070` | `#eceff2` | 5.56 | 4.5 | pass |
| light | ink-2 on header bar | `#536070` | `#dfe3e6` | 4.97 | 4.5 | pass |
| light | ink-2 on well | `#536070` | `#f6f6f6` | 5.93 | 4.5 | pass |
| light | accent text on view | `#2d5686` | `#ffffff` | 7.54 | 4.5 | pass |
| light | accent text on ground | `#2d5686` | `#eceff2` | 6.53 | 4.5 | pass |
| light | on-accent on accent (suggested button) | `#ffffff` | `#2d5686` | 7.54 | 4.5 | pass |
| light | ink on selected row | `#1a2027` | `#d3dbe4` | 11.74 | 4.5 | pass |
| light | ok on view | `#2c7548` | `#ffffff` | 5.61 | 4.5 | pass |
| light | warn on view | `#8a5a00` | `#ffffff` | 5.93 | 4.5 | pass |
| light | danger on view | `#b0343a` | `#ffffff` | 6.18 | 4.5 | pass |
| light | on-danger on danger (destructive button) | `#ffffff` | `#b0343a` | 6.18 | 4.5 | pass |
| light | edge (input border) on view | `#7e8894` | `#ffffff` | 3.60 | 3.0 | pass |
| light | edge on ground | `#7e8894` | `#eceff2` | 3.12 | 3.0 | pass |
| light | accent focus ring on view | `#2d5686` | `#ffffff` | 7.54 | 3.0 | pass |
| light | accent focus ring on ground | `#2d5686` | `#eceff2` | 6.53 | 3.0 | pass |
| dark | ink on view | `#e6e9ed` | `#161a1e` | 14.36 | 4.5 | pass |
| dark | ink on ground | `#e6e9ed` | `#1d2227` | 13.16 | 4.5 | pass |
| dark | ink on header bar | `#e6e9ed` | `#31363b` | 10.02 | 4.5 | pass |
| dark | ink-2 on view | `#9aa5b0` | `#161a1e` | 6.98 | 4.5 | pass |
| dark | ink-2 on ground | `#9aa5b0` | `#1d2227` | 6.40 | 4.5 | pass |
| dark | ink-2 on header bar | `#9aa5b0` | `#31363b` | 4.87 | 4.5 | pass |
| dark | ink-2 on well | `#9aa5b0` | `#202428` | 6.24 | 4.5 | pass |
| dark | accent text on view | `#8aaad0` | `#161a1e` | 7.28 | 4.5 | pass |
| dark | accent text on ground | `#8aaad0` | `#1d2227` | 6.67 | 4.5 | pass |
| dark | on-accent on accent (suggested button) | `#0f151c` | `#8aaad0` | 7.64 | 4.5 | pass |
| dark | ink on selected row | `#e6e9ed` | `#333d49` | 9.05 | 4.5 | pass |
| dark | ok on view | `#7bbd95` | `#161a1e` | 7.96 | 4.5 | pass |
| dark | warn on view | `#d2a85a` | `#161a1e` | 7.90 | 4.5 | pass |
| dark | danger on view | `#e38d8d` | `#161a1e` | 7.05 | 4.5 | pass |
| dark | on-danger on danger (destructive button) | `#1a0c0d` | `#e38d8d` | 7.68 | 4.5 | pass |
| dark | edge (input border) on view | `#79828c` | `#161a1e` | 4.48 | 3.0 | pass |
| dark | edge on ground | `#79828c` | `#1d2227` | 4.11 | 3.0 | pass |
| dark | accent focus ring on view | `#8aaad0` | `#161a1e` | 7.28 | 3.0 | pass |
| dark | accent focus ring on ground | `#8aaad0` | `#1d2227` | 6.67 | 3.0 | pass |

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

Inputs are 16 px on phone to prevent iOS zoom.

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
| Breadcrumb | Collapse pattern: first item, an ellipsis menu with the middle items, the last two. Below 330 px of available width: the ellipsis menu (all ancestors) and the last item |
| Tabs | Never wrap. Six tabs. Below 470 px of panel width: icons only, the selected tab shows its label; below 390 px: icons only. Tooltip on each |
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
