// SPDX-License-Identifier: AGPL-3.0-only
//! Redaction of secret values from every text that leaves the connection manager.
//!
//! A [`Redactor`] knows the secret values of one server (environment variables and headers
//! marked secret). Everything that is shown, journaled, logged or sent to a client for that
//! server goes through it first: tool output, error messages, the diagnostics of a failed
//! start, call arguments. A value is matched as it is, JSON-escaped, percent-encoded and as
//! base64 (a header such as `Authorization: Basic ...` is echoed in that form).

use base64::Engine as _;
use serde_json::Value;

/// What replaces a secret.
pub const MASK: &str = "[redacted]";
/// Secrets shorter than this cannot be told apart from ordinary text and are refused at input.
pub const MIN_SECRET_LEN: usize = 4;

#[derive(Clone, Debug, Default)]
pub struct Redactor {
    needles: Vec<String>,
}

fn percent(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

impl Redactor {
    pub fn new<I, S>(secrets: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut needles: Vec<String> = Vec::new();
        for entry in secrets {
            let text = entry.as_ref();
            if text.len() < MIN_SECRET_LEN {
                continue;
            }
            let json = serde_json::to_string(text).unwrap_or_default();
            let json = json.trim_matches('"').to_string();
            let b64 = base64::engine::general_purpose::STANDARD.encode(text);
            let b64_url = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text);
            // A header value such as `Bearer <token>` is often echoed without its scheme word.
            let bare = text.split_once(' ').filter(|(scheme, _)| scheme.chars().all(|c| c.is_ascii_alphabetic())).map(|(_, rest)| rest.trim().to_string());
            let mut forms = vec![text.to_string(), json, percent(text), b64, b64_url];
            forms.extend(bare);
            for form in forms {
                if form.len() >= MIN_SECRET_LEN && !needles.contains(&form) {
                    needles.push(form);
                }
            }
        }
        // Longest first, so that a secret that contains another one is masked whole.
        needles.sort_by_key(|needle| std::cmp::Reverse(needle.len()));
        Redactor { needles }
    }

    pub fn is_empty(&self) -> bool {
        self.needles.is_empty()
    }

    pub fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        for needle in &self.needles {
            if out.contains(needle.as_str()) {
                out = out.replace(needle.as_str(), MASK);
            }
        }
        out
    }

    pub fn redact_value(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.redact(text)),
            Value::Array(items) => Value::Array(items.iter().map(|item| self.redact_value(item)).collect()),
            Value::Object(map) => {
                Value::Object(map.iter().map(|(key, item)| (self.redact(key), self.redact_value(item))).collect())
            }
            other => other.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_masked_in_every_form_it_may_take() {
        let secret = "tok_Abc 123/+=\"x";
        let r = Redactor::new([secret]);
        for shown in [
            secret.to_string(),
            serde_json::to_string(secret).unwrap(),
            percent(secret),
            base64::engine::general_purpose::STANDARD.encode(secret),
        ] {
            let text = format!("before {shown} after");
            assert!(!r.redact(&text).contains(shown.trim_matches('"')), "{shown}");
        }
    }

    #[test]
    fn short_values_are_not_secrets_and_json_is_walked() {
        let r = Redactor::new(["ab", "longsecret1"]);
        assert_eq!(r.redact("ab longsecret1"), format!("ab {MASK}"));
        let value = serde_json::json!({ "k": ["xx longsecret1"], "longsecret1": 1 });
        let masked = r.redact_value(&value).to_string();
        assert!(!masked.contains("longsecret1"));
    }
}
