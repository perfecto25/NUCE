//! `TextMate` tokenization for Nuce.
//!
//! This crate is a port of vscode-textmate (the engine behind VS Code's syntax highlighting)
//! together with the glue VS Code puts around it: grammar contributions, embedded languages,
//! token types, injections and tokenization limits. Grammars and language data are read through
//! an [`AssetSource`], so built-in data (from `nuce-assets`) and future extension data use the
//! same path.
//!
//! It also holds the color themes ([`theme`]) and language identification ([`languages`]).
//!
//! Offsets are UTF-8 byte offsets. Only the line-length limit is measured in UTF-16 code units,
//! to stay identical to VS Code's `editor.maxTokenizationLineLength`.

pub mod codec;
pub mod color;
#[cfg(feature = "counters")]
pub mod counters;
pub mod languages;
pub mod source;
pub mod textmate;
pub mod theme;
pub mod tokens;

pub use codec::LanguageIdCodec;
pub use color::{Color, FontStyle};
pub use languages::LanguageId;
pub use source::{AssetSource, BuiltinSource};
pub use textmate::{
    EncodedLineTokens, Grammar, LineTokenizer, Registry, StateStack, TimeLimit, Token,
    TokenizeLineResult, TokenizeLineResult2,
};
pub use theme::{ColorTheme, ThemeType};
pub use tokens::{RegistryHandle, TokenizedDocument, TokenizerTuning, Waker, WorkerMode};
