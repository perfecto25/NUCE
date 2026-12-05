//! Access counters per asset category, enabled by the `counters` feature.
//!
//! Every call into a lookup function counts once, whether or not it finds the asset.

use std::sync::atomic::{AtomicUsize, Ordering};

/// What a lookup asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    /// `grammar`
    Grammar,
    /// `language_configuration`
    LanguageConfiguration,
    /// `theme`
    Theme,
    /// `languages_json`, `themes_json`, `source`, `licenses_json`
    Index,
}

static COUNTS: [AtomicUsize; 4] = [
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
];

pub(crate) fn record(category: Category) {
    COUNTS[category as usize].fetch_add(1, Ordering::Relaxed);
}

/// Lookups recorded for `category` since the last [`reset`].
#[must_use]
pub fn count(category: Category) -> usize {
    COUNTS[category as usize].load(Ordering::Relaxed)
}

/// Set every counter to zero.
pub fn reset() {
    for c in &COUNTS {
        c.store(0, Ordering::Relaxed);
    }
}
