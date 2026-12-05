//! The language id codec: a small, stable mapping between language ids (`"rust"`) and the 8-bit
//! numbers stored in encoded token metadata. Port of the role of VS Code's `LanguageIdCodec`.

use std::collections::HashMap;
use std::sync::RwLock;

/// Number reserved for "no language" (the `null` language in VS Code).
pub const NULL_LANGUAGE_ID: u32 = 0;
/// Number of `plaintext`, registered first, as in VS Code.
pub const PLAINTEXT_LANGUAGE_ID: u32 = 1;
/// Language numbers must fit the 8 bits of `EncodedTokenAttributes`.
pub const MAX_LANGUAGE_ID: u32 = 255;

/// Interns language ids as small numbers, in order of first use. Thread-safe.
#[derive(Debug)]
pub struct LanguageIdCodec {
    inner: RwLock<Inner>,
}

#[derive(Debug)]
struct Inner {
    by_name: HashMap<String, u32>,
    names: Vec<String>,
}

impl Default for LanguageIdCodec {
    fn default() -> Self {
        Self::new()
    }
}

impl LanguageIdCodec {
    #[must_use]
    pub fn new() -> Self {
        let mut by_name = HashMap::new();
        by_name.insert("plaintext".to_string(), PLAINTEXT_LANGUAGE_ID);
        Self {
            inner: RwLock::new(Inner {
                by_name,
                names: vec!["unknown".to_string(), "plaintext".to_string()],
            }),
        }
    }

    /// The number for `language`, assigning the next free one on first use. Returns
    /// [`NULL_LANGUAGE_ID`] if all 255 numbers are taken.
    pub fn encode(&self, language: &str) -> u32 {
        if let Some(&id) = self.inner.read().unwrap().by_name.get(language) {
            return id;
        }
        let mut inner = self.inner.write().unwrap();
        if let Some(&id) = inner.by_name.get(language) {
            return id;
        }
        let next = u32::try_from(inner.names.len()).unwrap_or(u32::MAX);
        if next > MAX_LANGUAGE_ID {
            return NULL_LANGUAGE_ID;
        }
        inner.names.push(language.to_string());
        inner.by_name.insert(language.to_string(), next);
        next
    }

    /// The language id for `number`, or `"unknown"` for the null language and unassigned numbers.
    pub fn decode(&self, number: u32) -> String {
        let inner = self.inner.read().unwrap();
        inner
            .names
            .get(number as usize)
            .cloned()
            .unwrap_or_else(|| "unknown".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plaintext_is_one_and_ids_are_stable() {
        let codec = LanguageIdCodec::new();
        assert_eq!(codec.encode("plaintext"), PLAINTEXT_LANGUAGE_ID);
        let rust = codec.encode("rust");
        assert_eq!(rust, 2);
        assert_eq!(codec.encode("rust"), rust);
        assert_eq!(codec.decode(rust), "rust");
        assert_eq!(codec.decode(NULL_LANGUAGE_ID), "unknown");
    }

    #[test]
    fn exhausted_ids_map_to_null() {
        let codec = LanguageIdCodec::new();
        for i in 0..300 {
            let id = codec.encode(&format!("lang{i}"));
            assert!(id <= MAX_LANGUAGE_ID);
        }
        assert_eq!(codec.encode("lang299"), NULL_LANGUAGE_ID);
    }
}
