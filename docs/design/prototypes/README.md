# Scribe 2 interface prototype

Static, no framework, no network, no tracker. Plain HTML, CSS and vanilla JavaScript with realistic sample data.

Run: `python3 -m http.server 8000` in this directory, then open `http://127.0.0.1:8000/index.html`. The floating Screens button (the folder menu on a phone) lists every screen. Hash routes are listed in `../screens.md`.

- `css/tokens.css`: six named colours per theme and the scales.
- `css/base.css`: components. `css/screens.css`: shell and screens.
- `js/`: `core.js` state, routing, dialogs, menus; `shell.js` sidebar, drag and drop, search; `folder.js` chat and panel frame; `panels.js` the six tabs; `globals.js` global screens; `icons.js` the own icon set.
- `locales/fr.js` and `locales/en.js`: interface strings. `locales/fixtures-fr.js`: sample data (French, synthetic).
- `checks/acceptance.mjs`: automated acceptance checks; `checks/contrast.py`: palette contrast.
- `fonts/`: Geist under the SIL Open Font License.

Theme: Settings or the main menu (Light, Dark, Automatic). Language: French or English.
