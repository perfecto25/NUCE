//! The `counters` feature. One test function, because the counters are process-global.
#![cfg(feature = "counters")]

use nuce_assets::counters::{Category, count, reset};

// spec: assets/embedded-assets-with-lazy-access
#[test]
fn counters_record_lookups_per_category_and_reset() {
    reset();
    for c in [
        Category::Grammar,
        Category::LanguageConfiguration,
        Category::Theme,
        Category::Index,
    ] {
        assert_eq!(count(c), 0);
    }
    let _ = nuce_assets::grammar("source.rust");
    let _ = nuce_assets::grammar("source.unknown");
    let _ = nuce_assets::language_configuration("rust");
    let _ = nuce_assets::theme("2026-dark.json");
    let _ = nuce_assets::theme("dark_modern.json");
    let _ = nuce_assets::theme("dark_plus.json");
    let _ = nuce_assets::languages_json();
    assert_eq!(count(Category::Grammar), 2);
    assert_eq!(count(Category::LanguageConfiguration), 1);
    assert_eq!(count(Category::Theme), 3);
    assert_eq!(count(Category::Index), 1);
    reset();
    assert_eq!(count(Category::Grammar), 0);
    assert_eq!(count(Category::Theme), 0);
}
