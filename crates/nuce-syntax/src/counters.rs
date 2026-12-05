//! Process-wide counters for startup and laziness measurements, enabled by the `counters`
//! feature. They count work done by this crate, not by `nuce-assets`.

use std::sync::atomic::{AtomicUsize, Ordering};

static GRAMMAR_PARSES: AtomicUsize = AtomicUsize::new(0);
static REGEX_COMPILES: AtomicUsize = AtomicUsize::new(0);
static TOKENIZE_CALLS: AtomicUsize = AtomicUsize::new(0);
static WORKER_THREADS: AtomicUsize = AtomicUsize::new(0);
static LANGUAGE_REGISTRIES: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn record_grammar_parse() {
    GRAMMAR_PARSES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_regex_compile() {
    REGEX_COMPILES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_tokenize_call() {
    TOKENIZE_CALLS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_language_registry() {
    LANGUAGE_REGISTRIES.fetch_add(1, Ordering::Relaxed);
}

/// Language registries built (`languages::LanguageRegistry::new`) since the last [`reset`].
#[must_use]
pub fn language_registries() -> usize {
    LANGUAGE_REGISTRIES.load(Ordering::Relaxed)
}

/// Lines run through the tokenizer (by tokenized documents) since the last [`reset`].
#[must_use]
pub fn tokenize_calls() -> usize {
    TOKENIZE_CALLS.load(Ordering::Relaxed)
}

/// Record the start of a tokenizer worker thread (called by the worker, from group 4 on).
pub fn record_worker_thread() {
    WORKER_THREADS.fetch_add(1, Ordering::Relaxed);
}

/// Grammar JSON files parsed since the last [`reset`].
#[must_use]
pub fn grammar_parses() -> usize {
    GRAMMAR_PARSES.load(Ordering::Relaxed)
}

/// Regular expressions compiled since the last [`reset`].
#[must_use]
pub fn regex_compiles() -> usize {
    REGEX_COMPILES.load(Ordering::Relaxed)
}

/// Tokenizer worker threads started since the last [`reset`].
#[must_use]
pub fn worker_threads() -> usize {
    WORKER_THREADS.load(Ordering::Relaxed)
}

/// Set every counter to zero.
pub fn reset() {
    GRAMMAR_PARSES.store(0, Ordering::Relaxed);
    REGEX_COMPILES.store(0, Ordering::Relaxed);
    TOKENIZE_CALLS.store(0, Ordering::Relaxed);
    WORKER_THREADS.store(0, Ordering::Relaxed);
    LANGUAGE_REGISTRIES.store(0, Ordering::Relaxed);
}
