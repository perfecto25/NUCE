//! The `TextMate` engine: a port of vscode-textmate with VS Code's grammar registration rules.
// The engine is a line-by-line port of vscode-textmate: its long functions, argument lists and
// bit-field casts are kept as upstream has them so the two stay easy to compare.
#![allow(
    clippy::too_many_lines,
    clippy::too_many_arguments,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::items_after_statements,
    clippy::single_match_else
)]

mod compiler;
pub mod encoded;
mod grammar;
mod matcher;
mod raw;
mod registry;
mod rule;
mod scanner;
mod scope;
mod tokenize;
mod tokenizer;
mod utils;

pub use grammar::{Grammar, Token, TokenizeLineResult, TokenizeLineResult2};
pub use raw::RawGrammar;
pub use registry::Registry;
pub use scanner::{regex_compile_error_log, regex_compile_errors};
pub use scope::{
    AttributedScopeStack, NoTheme, ScopePath, StateStack, StyleAttributes, ThemeProvider,
};
pub use tokenize::TimeLimit;
pub use tokenizer::{EncodedLineTokens, LineTokenizer};
