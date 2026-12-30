# Accessibility

Target: WCAG 2.2 level AA (https://www.w3.org/TR/WCAG22/), WAI-ARIA Authoring Practices patterns (https://www.w3.org/WAI/ARIA/apg/patterns/). These are normative or institutional sources; the prototype implements what is listed here and the gaps are declared.

## Contrast
Computed for every text and control pair in both themes (table in design-system.md): text at least 4.5:1, input boundaries and focus rings at least 3:1. `prefers-contrast: more` darkens hairlines and secondary text.

## Targets
Coarse pointer or width up to 720 px: every interactive element at least 44 by 44 px (rows, buttons, tabs, tree rows, bottom bar at 56 px). Pointer on desktop: 34 px high controls, 24 px minimum everywhere (tree chevron 24 px wide), which satisfies WCAG 2.2 criterion 2.5.8 but not the 44 px recommendation. Decision: dense desktop is kept for data-heavy surfaces; the owner works on a phone for touch and on a desktop with a pointer.

## Focus
2 px accent outline with 2 px offset on every control (`:focus-visible`). Focus is never hidden by sticky bars. Dialogs trap focus, move it to the first field or action, and restore it to the opener on close. The skip link jumps to the content.

## Keyboard map
| Context | Keys |
|---|---|
| Anywhere | Ctrl K search, Ctrl N new folder, F10 main menu, Ctrl ? shortcuts, Escape closes the top layer |
| Tree | Up, Down, Home, End, Right expands or enters, Left collapses or goes to parent, Enter opens, F2 rename, Shift F10 or Menu key context menu, Alt Up or Alt Down Move to… |
| Tabs | Left, Right, Home, End move and activate (automatic activation) |
| Lists and menus | Up, Down, Enter, Escape |
| Splitter | Left and Right by 16 px, Home and End to limits, double click to reset |
| Composer | Enter sends on desktop, Shift Enter new line, Ctrl Enter sends |
| Cards | Enter opens the detail; the State field in the detail replaces drag and drop |

## Semantics and labels
Tree: `role=tree`, `treeitem`, `aria-level`, `aria-expanded`, `aria-selected`, roving tabindex. Tabs: `tablist`, `tab`, `tabpanel`, `aria-controls`, `aria-selected`. Chat log: `role=log`, polite live region; toasts and the typing indicator use `role=status`; errors use `role=alert`. Switches use `role=switch` and `aria-checked`; segmented controls use `radiogroup` or `aria-pressed`. Status dots always have a text alternative (`role=img` with a label, or visible text). Icon-only buttons have `aria-label` and a tooltip. Charts have a text alternative. Page language follows the interface language.

## Motion and preferences
Reduced motion removes transitions, shimmer and pulse. Colour scheme follows the system with a manual override. Text can be zoomed to 200 percent without loss because layouts use relative units and wrap.

## Known gaps in the prototype (to close in implementation)
- Drag and drop has the alternatives Move to… (menu and Alt arrows) for folders and files and a State field for cards, but cards cannot be reordered inside a column with the keyboard.
- Dialog focus trap is simple (first and last element); a library-grade trap is advised.
- Live announcements for background bot activity (a bot finished) are not simulated.
- Tested by script for overflow, tab wrap, large radii and target size; not tested with a screen reader. A manual pass with VoiceOver (iOS and macOS), Orca and NVDA is required before release.
- Automated axe or Lighthouse runs were not available in the build environment.

## Review pass (2026-12-30)
Fixed: switch off state 3:1, hover, pressed and selected text at 4.5:1 (118 pairs scripted), chart series at 3:1 with direct labels, status never colour alone, forced-colors rules, rem type with 16 px body on touch, selects with names, radios without aria-pressed, focusable scrollable regions, 400 percent zoom layout, composer and splitter focus rings, a hidden h1 per folder view, skip link and region labels in the interface language.
Still open: screen reader pass, keyboard reordering of cards, keyboard path for the custom-tab frame (the frame is opaque to the host), live announcements for background activity.

## Tree view
The diagram nodes are focusable `treeitem`s with arrows (left and right fold and move to parent or first child, up and down siblings), Enter opens the folder, A assigns, Shift F10 or Menu opens the node menu. Dragging has alternatives (node menu, key A, palette pick). The outline view is a full alternative with the same actions and is the default on phones. Zoom and pan have buttons; the mini-map is decorative and labelled.
