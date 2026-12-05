// Ported from VS Code `src/vs/workbench/services/textMate/browser/tokenizationSupport/
// textMateTokenizationSupport.ts` and `tokenizationSupportWithLineLimit.ts` (MIT, Copyright (c)
// Microsoft Corporation), at tag 1.149.0.

//! The limits VS Code puts around the grammar: lines of 20,000 or more UTF-16 code units are
//! not tokenized, a line that takes over 500 ms is abandoned, and an abandoned line leaves the
//! state unchanged.

use std::sync::Arc;
use std::time::Duration;

use super::encoded;
use super::grammar::Grammar;
use super::scope::StateStack;
use super::tokenize::TimeLimit;

/// VS Code's `editor.maxTokenizationLineLength` default.
pub const DEFAULT_MAX_TOKENIZATION_LINE_LENGTH: usize = 20_000;
/// The per-line time limit VS Code passes to `tokenizeLine2`.
pub const DEFAULT_LINE_TIME_LIMIT: Duration = Duration::from_millis(500);

/// The result of tokenizing one line with the limits applied.
#[derive(Clone, Debug)]
pub struct EncodedLineTokens {
    /// `(start byte offset, metadata)` pairs, flattened.
    pub tokens: Vec<u32>,
    /// The state for the next line. After a long line or a slow line this is the start state.
    pub end_state: Arc<StateStack>,
    /// True if the line hit the time limit.
    pub stopped_early: bool,
}

/// Tokenizes lines of one document's language with VS Code's limits.
pub struct LineTokenizer {
    grammar: Arc<Grammar>,
    max_line_length: usize,
    time_limit: TimeLimit,
}

impl LineTokenizer {
    /// A tokenizer with the default limits (20,000 UTF-16 code units, 500 ms).
    #[must_use]
    pub fn new(grammar: Arc<Grammar>) -> Self {
        Self {
            grammar,
            max_line_length: DEFAULT_MAX_TOKENIZATION_LINE_LENGTH,
            time_limit: TimeLimit::new(DEFAULT_LINE_TIME_LIMIT),
        }
    }

    /// Lines of at least `n` UTF-16 code units are not tokenized.
    #[must_use]
    pub fn with_max_line_length(mut self, n: usize) -> Self {
        self.max_line_length = n;
        self
    }

    /// Override the per-line time limit (tests lower it).
    #[must_use]
    pub fn with_time_limit(mut self, limit: TimeLimit) -> Self {
        self.time_limit = limit;
        self
    }

    #[must_use]
    pub fn grammar(&self) -> &Arc<Grammar> {
        &self.grammar
    }

    /// The state before the first line.
    #[must_use]
    pub fn initial_state(&self) -> Arc<StateStack> {
        self.grammar.initial_state()
    }

    /// Tokenize `line` (without its line terminator) from `state`.
    #[must_use]
    pub fn tokenize(&self, line: &str, state: &Arc<StateStack>) -> EncodedLineTokens {
        // Do not attempt to tokenize if a line is too long. UTF-16 length never exceeds the
        // UTF-8 length, so the exact count is only needed for long lines.
        if line.len() >= self.max_line_length && utf16_len(line) >= self.max_line_length {
            return EncodedLineTokens {
                tokens: vec![0, encoded::null_token(self.grammar.initial_language())],
                end_state: state.clone(),
                stopped_early: false,
            };
        }

        let result = self
            .grammar
            .tokenize_line2(line, state, Some(self.time_limit));
        if result.stopped_early {
            // Return the state at the beginning of the line.
            return EncodedLineTokens {
                tokens: result.tokens,
                end_state: state.clone(),
                stopped_early: true,
            };
        }
        // Try to save an object if possible.
        let end_state = if **state == *result.rule_stack {
            state.clone()
        } else {
            result.rule_stack
        };
        EncodedLineTokens {
            tokens: result.tokens,
            end_state,
            stopped_early: false,
        }
    }
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}
