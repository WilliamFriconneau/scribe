// SPDX-License-Identifier: AGPL-3.0-only
//! Embeds every file under `assets/bots/ui/` (the Scribe 2 interface) without a hand-kept list:
//! a front-end agent adds a file and it is served, with no Rust edit and no merge conflict.
//! Writes `$OUT_DIR/ui_assets.rs`, a table of (path relative to `assets/bots/`, content type, bytes).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn kind(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "webmanifest" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let base = manifest.join("assets/bots");
    let ui = base.join("ui");
    println!("cargo:rerun-if-changed={}", ui.display());
    let mut files = Vec::new();
    collect(&ui, &mut files);
    files.sort();
    // One value per set of interface files: they are served under it and cached for good.
    let mut hasher = DefaultHasher::new();
    for file in &files {
        file.strip_prefix(&base).unwrap().to_string_lossy().replace('\\', "/").hash(&mut hasher);
        std::fs::read(file).unwrap().hash(&mut hasher);
    }
    let mut code = String::from("pub const UI_FILES: &[(&str, &str, &[u8])] = &[\n");
    for file in &files {
        let relative = file
            .strip_prefix(&base)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        writeln!(
            code,
            "    ({relative:?}, {:?}, include_bytes!({:?})),",
            kind(file),
            file.display().to_string()
        )
        .unwrap();
    }
    code.push_str("];\n");
    writeln!(code, "pub const UI_VERSION: &str = \"v-{:016x}\";", hasher.finish()).unwrap();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("ui_assets.rs");
    std::fs::write(out, code).unwrap();
}
