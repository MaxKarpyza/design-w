//! A secret string that never prints itself.
//!
//! Keys are masked everywhere — logs, the run journal, provider errors and the settings export
//! (R13). Masking is a property of the value, not a rule each call site has to remember.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An API key or other credential.
///
/// `Debug` and `Display` both print [`Secret::masked`], so a key cannot reach a log line, an error
/// message or a debug dump by accident. The plain value is only available through
/// [`Secret::expose`], which is called where the request is actually built.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The real value, for the one place that puts it on the wire.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// A stable, non-reversible hint: enough to tell two keys apart in a log, not enough to use.
    pub fn masked(&self) -> String {
        mask(&self.0)
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.masked())
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.masked())
    }
}

/// Masks a secret for display: `sk-l…cdef` for long keys, `…` for short ones.
pub fn mask(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    match chars.len() {
        0 => "…".to_string(),
        1..=8 => "…".to_string(),
        n => {
            let head: String = chars.iter().take(4).collect();
            let tail: String = chars.iter().skip(n.saturating_sub(4)).collect();
            format!("{head}…{tail}")
        }
    }
}

/// Replaces every occurrence of `secret` in `text` with its mask.
///
/// Provider errors can echo the request back; this is the second line of defence after `Secret`.
pub fn scrub(text: &str, secret: &Secret) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    text.replace(secret.expose(), &secret.masked())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_display_never_show_the_key() {
        let s = Secret::new("sk-live-0123456789abcdef");
        assert_eq!(format!("{s:?}"), "sk-l…cdef");
        assert_eq!(format!("{s}"), "sk-l…cdef");
        assert!(!format!("{s:?}").contains("0123456789"));
    }

    #[test]
    fn short_keys_are_fully_hidden() {
        assert_eq!(mask("abc"), "…");
        assert_eq!(mask(""), "…");
    }

    #[test]
    fn scrub_removes_the_real_value() {
        let s = Secret::new("sk-live-0123456789abcdef");
        let text = "401: key sk-live-0123456789abcdef rejected";
        let out = scrub(text, &s);
        assert!(!out.contains("sk-live-0123456789abcdef"));
        assert!(out.contains("sk-l…cdef"));
    }
}
