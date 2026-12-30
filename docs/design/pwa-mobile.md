# PWA and mobile

The phone is a first-class target (iPhone first, then desktop), not a shrunk desktop. Sources: web app manifest (https://www.w3.org/TR/appmanifest/), Web Push on iOS (WebKit announcement, 2023: https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/), Web Share Target (https://developer.chrome.com/docs/capabilities/web-apis/web-share-target; not supported by Safari at the time of writing, to re-verify), Visual Viewport API (https://developer.mozilla.org/docs/Web/API/Visual_Viewport_API). These are specification and vendor documentation; platform support changes, so each point must be re-checked when building.

## 1. Navigation on a phone
- Navigation split view collapsed: the folder tree is the first, full-screen page. Selecting a folder pushes the folder page; the back chevron returns to the tree. The breadcrumb collapses to an ellipsis menu (all ancestors) and the current folder below 330 px.
- Bottom bar in a folder, six slots: Chat, Memory, Files, Todo, Laws, More. More is a sheet: Truths, Config, custom tabs, Add a tab, then global entries (Search, Approvals, Connections, All files, Settings). Search is also a button in every header bar. A badge on Chat shows approvals waiting. The bar is hidden only when the visual viewport shrinks (virtual keyboard), never on focus, and the Send button keeps the focus in the text area so a tap always sends.
- One large primary action, reachable with the thumb: a 56 px round button on pages that have no visible entry field (Todo with a native source, Memory). It is hidden when the source is read only. Laws and Files already show their own entry control.
- Gestures: swipe back is the browser edge gesture; the app does not intercept it. Pull to refresh on lists is a planned enhancement (the server can reload the folder); the prototype does not simulate it.
- Long press on a tree row opens the folder menu (rename, icon, Move to…, link, delete). Move to… replaces drag and drop and opens a searchable folder list. The same applies to files.
- Targets 44 px minimum, bottom bar 56 px, tree rows 48 px, inputs 16 px font to avoid zoom.
- Thumb zone: primary action and composer in the bottom third; destructive actions never in the thumb zone without a confirmation sheet.

## 2. Installability
Manifest (`prototypes/manifest.webmanifest` is a working example): name Scribe, short name Scribe, `display: standalone`, start URL the workspace, scope, `background_color` and `theme_color` matching the ground colour (`#eceff2` light, `#1d2227` dark through two `theme-color` meta tags with media queries), icons: any, maskable (safe zone of 80 percent) and monochrome, 192 and 512 PNG plus an SVG; shortcuts New message and Search; `share_target` for text, link and file.

iOS specifics:
- No install prompt exists. A quiet, dismissible banner on Home explains Share, Add to Home Screen, shown once (prototype: Home on a phone width).
- `apple-touch-icon` (180 px PNG), `apple-mobile-web-app-capable`, `apple-mobile-web-app-status-bar-style` (default; black-translucent only if the header bar is drawn under the status bar).
- Safe areas: `viewport-fit=cover` and `env(safe-area-inset-*)` padding on the bottom bar, toasts and sheets; the root uses `100dvh`, never `100vh`.
- No rubber-band layout shift: `overscroll-behavior: none` on the app shell, only inner containers scroll.
- Keyboard: the composer must stay visible above the virtual keyboard. Use `visualViewport` (resize and scroll events) to set a CSS variable with the visible height and pin the composer to it; hide the bottom bar while the keyboard is open (the prototype hides it with a class on focus).
- Colour scheme: `<meta name="color-scheme" content="light dark">` and two `theme-color` tags.

## 3. Offline and resilience
- A service worker caches the application shell (HTML, CSS, JS, font, icons) with a versioned cache and a stale-while-revalidate strategy for static files.
- Read-only cache of recently opened folders and notes (last 20 folders, notes by id) in IndexedDB. Offline state is a persistent banner: "You are offline. You are reading the copy of the last opened folders." Write controls that cannot work are disabled with a reason.
- Queue: messages and tasks written offline are stored with a client id, shown with a clock and "Waiting to send", with Retry and Cancel; on reconnect they are sent in order; the server deduplicates by client id.
- WebSocket: reconnect with exponential backoff and jitter; on `visibilitychange` to visible or `pageshow`, check the socket and resume from the last event id; iOS drops sockets when the app is suspended, so resume must be idempotent.
- No data loss in the composer: the draft is saved to local storage on every input and restored per folder.

## 4. Performance budget (mid-range phone, mobile data)
- First view under about 150 KB transferred (compressed): the shell, one font file (about 70 KB, subset to Latin and the used weights, loaded with `font-display: swap`), no framework runtime in the first paint.
- No layout shift (CLS under 0.05): fixed header heights, reserved space for the tab bar, skeletons with the final geometry, images with dimensions.
- Windowed lists for any list that can exceed 200 rows (a folder can hold 8,800 notes): fixed row height, only visible rows rendered (demonstrated in `#/f/journal/memory`).
- Skeletons, not spinners, for lists and panels; a spinner only inside a pending button.
- Code splitting per route (onboarding, connections, code map are loaded on demand).

## 5. Input
- Voice dictation entry in the composer and in the Laws and Truths add field (the server already has dictation); the entry is a toggle with a pressed state and a live region announcing listening.
- Attach: photo and file through the native pickers (camera or library), note picker.
- Web Share Target: sharing a link, text or file from another app lands in the inbox folder with a choice of folder before saving. Safari does not support the share target for web apps at the time of writing; on iOS the fallback is a Shortcut or the file picker in the composer (to re-verify).

## 6. Notifications
Web Push for approvals the bots wait for and for completed tasks. On iOS it works only for web apps added to the Home Screen (16.4 and later). Settings: quiet hours, per-folder control, per-kind control. In-app: badge on Home and on the folder row, and the app badge count where the platform allows. Notification payloads carry no note content, only a folder name and a kind.

## 7. Mobile versions of key screens (prototype, width 390)
Chat with thumb-friendly approval card (full-width buttons in the footer, 44 px), Laws and Truths with add by dictation, Todo as swipeable columns (scroll snap, 86 percent width so the next column peeks) and as a list, folder reorganisation by Move to… sheet, Connections as two vertical sections, Harnesses and accounts onboarding in sheets, Search as a full-height sheet.

## 8. Acceptance criteria
- Lighthouse (mobile preset): Performance 90 or more, Accessibility 100, Best practices 95 or more, PWA installable check passes (manifest, service worker, HTTPS or localhost, icons).
- Installable check on Chrome Android and Add to Home Screen on iOS Safari verified by hand.
- Offline check: load, open three folders, go offline, reload; shell and cached folders open; a queued message is sent after reconnection exactly once.
- Viewports 390 by 844, 360 by 800 and landscape 844 by 390: no horizontal scroll, bottom bar usable, composer above the keyboard, safe areas respected.
- First view at most 150 KB transferred on a cold cache; no layout shift measured.
- The automated checks in `prototypes/checks/acceptance.mjs` pass: no horizontal overflow at 360, 390, 1280 and 1440 px in both themes, tab strip never wraps, equal panel width across tabs, no multi-line chip or large radius around multi-line text, 44 px targets on phone.

## 9. Tree on a phone
The tree view defaults to the vertical outline (same data, same node menu, assignment through the menu or by picking an assistant then a branch). The diagram stays available with a toggle for tablets and landscape; the mini-map and legend are hidden below 720 px.
