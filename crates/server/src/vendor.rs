// SPDX-License-Identifier: AGPL-3.0-only
//! Vendored files of the chart framework (Vega-Lite): served by the
//! server, never by a CDN. The three libraries are embedded in the
//! binary (include_str!) from `vendor/vega/`, fixed versions listed in
//! `VERSIONS.md` with their sha256 fingerprints. A dashboard page loads them
//! through the local route (`script_tags`): the browser keeps them, instead
//! of downloading 845 KB again on every page. The route also serves the versions
//! attestation.

use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};

/// Contents of the three libraries, embedded at compile time.
pub const VEGA: &str = include_str!("../vendor/vega/vega.min.js");
pub const VEGA_LITE: &str = include_str!("../vendor/vega/vega-lite.min.js");
pub const VEGA_EMBED: &str = include_str!("../vendor/vega/vega-embed.min.js");
/// Attestation of versions, weights and fingerprints (see the vendor/vega folder).
pub const VERSIONS: &str = include_str!("../vendor/vega/VERSIONS.md");
/// BSD-3 licenses of the three packages, copied as is from npm.
pub const VEGA_LICENSE: &str = include_str!("../vendor/vega/vega-LICENSE.txt");
pub const VEGA_LITE_LICENSE: &str = include_str!("../vendor/vega/vega-lite-LICENSE.txt");
pub const VEGA_EMBED_LICENSE: &str = include_str!("../vendor/vega/vega-embed-LICENSE.txt");

/// Exact start of the `script_tags` tags, to which the security policy adds its nonce.
pub const SCRIPT_OPEN: &str = "<script src=\"/dash/vendor/";

/// The three loading tags. The Scribe version number is in the address:
/// an update changes the address, so never an old copy.
pub fn script_tags() -> String {
    ["vega.min.js", "vega-lite.min.js", "vega-embed.min.js"]
        .iter()
        .map(|name| format!("{SCRIPT_OPEN}{name}?v={}\"></script>", env!("CARGO_PKG_VERSION")))
        .collect()
}

/// Requested file name -> (content, MIME type).
fn asset(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "vega.min.js" => Some((VEGA, "text/javascript; charset=utf-8")),
        "vega-lite.min.js" => Some((VEGA_LITE, "text/javascript; charset=utf-8")),
        "vega-embed.min.js" => Some((VEGA_EMBED, "text/javascript; charset=utf-8")),
        "VERSIONS.md" => Some((VERSIONS, "text/markdown; charset=utf-8")),
        "vega-LICENSE.txt" => Some((VEGA_LICENSE, "text/plain; charset=utf-8")),
        "vega-lite-LICENSE.txt" => Some((VEGA_LITE_LICENSE, "text/plain; charset=utf-8")),
        "vega-embed-LICENSE.txt" => Some((VEGA_EMBED_LICENSE, "text/plain; charset=utf-8")),
        _ => None,
    }
}

/// Route `/dash/vendor/{file}`: serves a vendored file, fixed versions.
pub async fn vendor_file(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    let Some((content, mime)) = asset(&name) else {
        return (StatusCode::NOT_FOUND, "Fichier inconnu.").into_response();
    };
    // Fixed versions: long immutable cache; content changes its name if it
    // changes (fingerprints in VERSIONS.md).
    (
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable".to_string()),
        ],
        content,
    )
        .into_response()
}
