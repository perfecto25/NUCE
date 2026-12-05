// Ported from VS Code `src/vs/editor/common/model/textModel.ts` (the large-file thresholds),
// `model/textModelTokens.ts` and `tokens/contiguousTokensStore.ts` (MIT, Copyright (c)
// Microsoft Corporation), at tag 1.149.0. See the individual files.

//! Tokenized documents: per-line tokens that stay on screen while a worker thread keeps them
//! up to date.
//!
//! - [`TokenizedDocument`] is the UI-side handle. Every call on it is cheap and never runs the
//!   grammar: [`TokenizedDocument::accept_edit`] rebases the stored tokens in time proportional
//!   to the edited lines, [`TokenizedDocument::poll`] applies the worker's results and
//!   [`TokenizedDocument::line_tokens`] reads them.
//! - The worker (`worker`) loads the grammar, tokenizes forward from the first invalid line
//!   in small batches, stops where a line's end state converges, and tokenizes the visible
//!   lines first, with a guessed start state, when the visible range is past the frontier.
//!
//! Tokens are `(start byte, metadata)` pairs (see `line`). A line without tokens is drawn in
//! the editor foreground.

mod document;
mod line;
mod state;
mod store;
mod worker;

use std::sync::Arc;

pub use document::TokenizedDocument;
pub use worker::TokenizerTuning;

use nuce_text::TextBuffer;

use crate::textmate::Registry;

/// A callback that wakes the UI loop (the worker calls it after posting a batch).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// How the tokenizer worker runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerMode {
    /// A background thread per document.
    Thread,
    /// No thread: [`TokenizedDocument::run_worker_step`] runs one batch on the caller's thread
    /// (deterministic tests).
    Manual,
}

/// VS Code's `TextModel.LARGE_FILE_SIZE_THRESHOLD`: 20 MB, in UTF-16 code units.
pub const LARGE_FILE_SIZE_THRESHOLD: usize = 20 * 1024 * 1024;
/// VS Code's `TextModel.LARGE_FILE_LINE_COUNT_THRESHOLD`.
pub const LARGE_FILE_LINE_COUNT_THRESHOLD: u32 = 300 * 1000;

/// Whether a document of `utf16_len` code units and `line_count` lines is too large to tokenize
/// (`isTooLargeForTokenization`).
#[must_use]
pub fn exceeds_tokenization_limits(utf16_len: usize, line_count: u32) -> bool {
    utf16_len > LARGE_FILE_SIZE_THRESHOLD || line_count > LARGE_FILE_LINE_COUNT_THRESHOLD
}

/// Whether `buffer` is too large to tokenize: O(1), from the line count and the cached UTF-16
/// length (line breaks included, as VS Code measures it).
#[must_use]
pub fn is_too_large_for_tokenization(buffer: &TextBuffer) -> bool {
    exceeds_tokenization_limits(buffer.len_utf16(), buffer.line_count())
}

/// The grammar registry a document tokenizes with: the process-wide built-in one, or a shared
/// one (tests, other asset sources).
#[derive(Clone)]
pub enum RegistryHandle {
    Static(&'static Registry),
    Shared(Arc<Registry>),
}

impl RegistryHandle {
    #[must_use]
    pub fn get(&self) -> &Registry {
        match self {
            Self::Static(r) => r,
            Self::Shared(r) => r,
        }
    }
}

impl From<&'static Registry> for RegistryHandle {
    fn from(r: &'static Registry) -> Self {
        Self::Static(r)
    }
}

impl From<Arc<Registry>> for RegistryHandle {
    fn from(r: Arc<Registry>) -> Self {
        Self::Shared(r)
    }
}
