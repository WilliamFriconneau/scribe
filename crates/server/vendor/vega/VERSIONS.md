# Scribe dashboard framework - vendored external files

Vega-Lite is the chart framework for Scribe dashboards (choice of
12/12, see `arcula-tableaux-html-conception.md`). Files are **vendored**
in this folder and served by the Scribe server (local route, no CDN), then
injected into the dashboard page. No network load at runtime:
chart data arrives through the local bridge, never through `fetch`.

## Pinned versions (12/12)

| Package | Version | File | Weight (bytes) | Gzip weight (bytes) | sha256 |
|---|---|---|---|---|---|
| vega | 6.4.2 | `vega.min.js` | 520 846 | 179 836 | `6852e423775065a4c1c71d11345e455eaeda4a7b7b9f59d1764e5984504ed5f3` |
| vega-lite | 6.5.0 | `vega-lite.min.js` | 257 954 | 81 928 | `83e215e84e308ee8688fa6503ba0f1cf8a3c05c0d61df2841a0b92bf86809e00` |
| vega-embed | 7.5.0 | `vega-embed.min.js` | 67 111 | 22 760 | `e538a3555ac7481a8ece148524edc28928392021defe73a27933295066e1fe2b` |
| **Total** | | | **845 911** | **284 524** | |

Fingerprints checked after download from the npm registry (packages
`vega@6.4.2`, `vega-lite@6.5.0`, `vega-embed@7.5.0`), official minified build
files.

## Licenses

The three packages are published by the University of Washington (Interactive Data
Lab) under **BSD-3-Clause**:

- `vega-LICENSE.txt` (vega 6.4.2)
- `vega-lite-LICENSE.txt` (vega-lite 6.5.0)
- `vega-embed-LICENSE.txt` (vega-embed 7.5.0)

Full copies kept alongside.

## Note on network loading

`vega.min.js` contains an external data loader (`fetch`) used by
Vega when a spec requests a data URL. Scribe specs use only
**inline** data (JSON passed by the bridge), so no `fetch` is emitted at
runtime; the page CSP blocks `connect-src` anyway.

## Updating

- Download the new minified files from npm, copy the licenses again.
- Remove the old files and licenses from the folder.
- Note the new versions, weights, gzip weights and sha256 here (column removed?
  no: replace the rows).
- Update the constants in `vendor.rs` (exposed file names).
