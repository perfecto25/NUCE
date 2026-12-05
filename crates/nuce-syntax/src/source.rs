//! Where grammars, language data and themes come from.
//!
//! Everything that reads assets does so through [`AssetSource`], so extension-provided data can
//! be added later next to the built-in data. A lookup walks the sources in order.

use std::borrow::Cow;

/// A provider of grammar, language-configuration, theme and index files.
///
/// All methods return raw bytes (JSON); a source answers `None` for files it does not have.
pub trait AssetSource: Send + Sync {
    /// The grammar file for a scope name such as `source.rust`.
    fn grammar(&self, scope: &str) -> Option<Cow<'static, [u8]>>;
    /// The language configuration for a language id.
    fn language_configuration(&self, id: &str) -> Option<Cow<'static, [u8]>>;
    /// A theme file by file name.
    fn theme(&self, file: &str) -> Option<Cow<'static, [u8]>>;
    /// The `languages.json` index: language and grammar contributions.
    fn languages(&self) -> Option<Cow<'static, [u8]>>;
    /// The `themes.json` index.
    fn themes(&self) -> Option<Cow<'static, [u8]>>;
}

/// The data vendored in `nuce-assets`, served straight from the binary's read-only data.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinSource;

impl AssetSource for BuiltinSource {
    fn grammar(&self, scope: &str) -> Option<Cow<'static, [u8]>> {
        nuce_assets::grammar(scope).map(Cow::Borrowed)
    }
    fn language_configuration(&self, id: &str) -> Option<Cow<'static, [u8]>> {
        nuce_assets::language_configuration(id).map(Cow::Borrowed)
    }
    fn theme(&self, file: &str) -> Option<Cow<'static, [u8]>> {
        nuce_assets::theme(file).map(Cow::Borrowed)
    }
    fn languages(&self) -> Option<Cow<'static, [u8]>> {
        Some(Cow::Borrowed(nuce_assets::languages_json()))
    }
    fn themes(&self) -> Option<Cow<'static, [u8]>> {
        Some(Cow::Borrowed(nuce_assets::themes_json()))
    }
}
