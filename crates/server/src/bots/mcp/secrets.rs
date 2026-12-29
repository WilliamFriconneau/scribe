// SPDX-License-Identifier: AGPL-3.0-only
//! Minimal secrets store of the MCP registry (#215, first increment).
//!
//! Secret values (environment variables and headers marked secret) are write-only: the API
//! never returns them, the journal and the logs never hold them, and an error never quotes them.
//! At rest they are sealed with XChaCha20-Poly1305 before they reach the database, in addition
//! to the encryption of the account database itself when it is on (SQLCipher):
//!
//! - an account with a keyring: the sealing key is derived (SHA-256, domain separated) from the
//!   random database key that the keyring unwraps, so it exists only while the account is unlocked;
//! - an account without a keyring (plain database): the sealing key is a random key file
//!   `mcp-secrets.key` (mode 0600) in the account directory. This protects a copy of the database
//!   file alone (a backup), not an attacker who reads the whole account directory.
//!
//! Each sealed value is bound to its account, server, kind and name (authenticated data), so a
//! value copied to another row does not open. Rotation is an overwrite.

use std::path::Path;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};

use crate::App;

const PREFIX: &str = "v1:";
const KEY_FILE: &str = "mcp-secrets.key";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    for chunk in out.chunks_mut(16) {
        let random = uuid::Uuid::new_v4();
        let bytes = random.as_bytes();
        chunk.copy_from_slice(&bytes[..chunk.len()]);
    }
    out
}

/// The sealing key of an account, or `None` when it cannot be had now (a locked account).
pub fn key_for(app: &App, account: &str) -> Option<[u8; 32]> {
    let dir = app.accounts_dir.join(account);
    if crate::keyring::Keyring::path(&dir).exists() {
        let database_key = app.unlock_keys.lock().ok()?.get(account).cloned()?;
        let mut hasher = Sha256::new();
        hasher.update(b"scribe-mcp-secrets/v1\0");
        hasher.update(database_key.as_bytes());
        return Some(hasher.finalize().into());
    }
    key_from_file(&dir.join(KEY_FILE))
}

fn key_from_file(path: &Path) -> Option<[u8; 32]> {
    if let Ok(text) = std::fs::read_to_string(path) {
        let bytes = unhex(text.trim())?;
        return bytes.try_into().ok();
    }
    let key: [u8; 32] = random_bytes();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options.open(path) {
        Ok(mut file) => {
            std::io::Write::write_all(&mut file, hex(&key).as_bytes()).ok()?;
            Some(key)
        }
        // Another request created it first.
        Err(_) => unhex(std::fs::read_to_string(path).ok()?.trim())?.try_into().ok(),
    }
}

fn aad(account: &str, server: &str, kind: &str, name: &str) -> Vec<u8> {
    format!("{account}\0{server}\0{kind}\0{name}").into_bytes()
}

pub fn seal(key: &[u8; 32], account: &str, server: &str, kind: &str, name: &str, plain: &str) -> Option<String> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce: [u8; 24] = random_bytes();
    let sealed = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain.as_bytes(), aad: &aad(account, server, kind, name) })
        .ok()?;
    Some(format!("{PREFIX}{}{}", hex(&nonce), hex(&sealed)))
}

pub fn open(key: &[u8; 32], account: &str, server: &str, kind: &str, name: &str, sealed: &str) -> Option<String> {
    let body = unhex(sealed.strip_prefix(PREFIX)?)?;
    if body.len() < 24 + 16 {
        return None;
    }
    let (nonce, cipher_text) = body.split_at(24);
    let cipher = XChaCha20Poly1305::new(key.into());
    let plain = cipher
        .decrypt(XNonce::from_slice(nonce), Payload { msg: cipher_text, aad: &aad(account, server, kind, name) })
        .ok()?;
    String::from_utf8(plain).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_opens_only_where_it_was_sealed() {
        let key: [u8; 32] = random_bytes();
        let sealed = seal(&key, "alice", "s1", "env", "TOKEN", "value-123").unwrap();
        assert!(!sealed.contains("value-123"));
        assert_eq!(open(&key, "alice", "s1", "env", "TOKEN", &sealed).as_deref(), Some("value-123"));
        assert!(open(&key, "alice", "s2", "env", "TOKEN", &sealed).is_none(), "another server");
        assert!(open(&key, "alice", "s1", "env", "OTHER", &sealed).is_none(), "another name");
        assert!(open(&key, "bob", "s1", "env", "TOKEN", &sealed).is_none(), "another account");
        let other: [u8; 32] = random_bytes();
        assert!(open(&other, "alice", "s1", "env", "TOKEN", &sealed).is_none(), "another key");
        // Two seals of the same value differ.
        assert_ne!(sealed, seal(&key, "alice", "s1", "env", "TOKEN", "value-123").unwrap());
    }

    #[test]
    fn the_key_file_is_created_once_and_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KEY_FILE);
        let first = key_from_file(&path).unwrap();
        assert_eq!(key_from_file(&path).unwrap(), first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
