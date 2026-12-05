//! Vendored VS Code grammars, language data and themes, embedded as static bytes.
//!
//! The data under `data/` is produced by `tools/import-vscodium`. Every lookup returns
//! `&'static [u8]` straight from the binary's read-only data: nothing is parsed, decompressed
//! or copied, and nothing is touched until a caller asks for it.

#[cfg(feature = "counters")]
pub mod counters;
mod generated;

type Table = &'static [(&'static str, &'static [u8])];

fn find(table: Table, key: &str) -> Option<&'static [u8]> {
    table
        .binary_search_by(|(k, _)| (*k).cmp(key))
        .ok()
        .map(|i| table[i].1)
}

/// The grammar file for a scope name such as `source.rust`.
#[must_use]
pub fn grammar(scope: &str) -> Option<&'static [u8]> {
    #[cfg(feature = "counters")]
    counters::record(counters::Category::Grammar);
    find(generated::GRAMMARS, scope)
}

/// The language configuration for a language id such as `rust`.
#[must_use]
pub fn language_configuration(language_id: &str) -> Option<&'static [u8]> {
    #[cfg(feature = "counters")]
    counters::record(counters::Category::LanguageConfiguration);
    find(generated::LANGUAGE_CONFIGURATIONS, language_id)
}

/// A theme file by file name, such as `dark_modern.json`.
#[must_use]
pub fn theme(file: &str) -> Option<&'static [u8]> {
    #[cfg(feature = "counters")]
    counters::record(counters::Category::Theme);
    find(generated::THEMES, file)
}

/// `languages.json`: language and grammar contributions in built-in registration order.
#[must_use]
pub fn languages_json() -> &'static [u8] {
    #[cfg(feature = "counters")]
    counters::record(counters::Category::Index);
    generated::LANGUAGES_JSON
}

/// `themes.json`: the `theme-defaults` theme list.
#[must_use]
pub fn themes_json() -> &'static [u8] {
    #[cfg(feature = "counters")]
    counters::record(counters::Category::Index);
    generated::THEMES_JSON
}

/// `SOURCE`: the VS Code tag and commit the data was imported from.
#[must_use]
pub fn source() -> &'static [u8] {
    #[cfg(feature = "counters")]
    counters::record(counters::Category::Index);
    generated::SOURCE
}

/// `licenses.json`: upstream, license and copyright of every vendored grammar.
#[must_use]
pub fn licenses_json() -> &'static [u8] {
    #[cfg(feature = "counters")]
    counters::record(counters::Category::Index);
    generated::LICENSES_JSON
}
