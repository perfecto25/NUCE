// Ported from vscode-textmate `src/grammar/grammar.ts` (`Grammar`, `_tokenize`) (MIT, Copyright
// (c) Microsoft Corporation), at commit faa1ee7b.

//! A grammar: raw rules compiled lazily on first use, tokenizing one line at a time from a
//! [`StateStack`].

use std::sync::{Arc, Mutex, MutexGuard};

use super::compiler::{Compiler, Inited, Injection};
use super::encoded::{self, StandardTokenType};
use super::matcher::create_matchers;
use super::raw::RawGrammar;
use super::registry::RegistryShared;
use super::rule::RuleTable;
use super::scope::{BasicScopeAttributesProvider, ScopeContext, StateStack, ThemeProvider};
use super::tokenize::{Engine, LineTokens, TimeLimit, TokenTypeMatcher, tokenize_string};

/// A token with the scopes that apply to it. Offsets are byte offsets into the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    /// Scope names from the root scope to the innermost scope.
    pub scopes: Vec<Arc<str>>,
}

/// The result of [`Grammar::tokenize_line`].
#[derive(Clone, Debug)]
pub struct TokenizeLineResult {
    pub tokens: Vec<Token>,
    /// The state to pass to the next line.
    pub rule_stack: Arc<StateStack>,
    /// True if tokenization stopped because the time limit was reached.
    pub stopped_early: bool,
}

/// The result of [`Grammar::tokenize_line2`].
#[derive(Clone, Debug)]
pub struct TokenizeLineResult2 {
    /// Pairs of `(start byte offset, encoded metadata)`, flattened: token `i` is at `2*i`
    /// and `2*i + 1`.
    pub tokens: Vec<u32>,
    /// The state to pass to the next line.
    pub rule_stack: Arc<StateStack>,
    /// True if tokenization stopped because the time limit was reached.
    pub stopped_early: bool,
}

struct Compiled {
    table: RuleTable,
    root_id: u32,
    injections: Vec<Injection>,
}

struct GrammarInner {
    raw: Arc<RawGrammar>,
    shared: Arc<RegistryShared>,
    compiled: Option<Compiled>,
    scopes: ScopeContext,
    token_type_matchers: Vec<TokenTypeMatcher>,
}

/// A grammar. It is shared between threads; tokenizing a line takes an internal lock, so two
/// threads tokenizing with the same grammar take turns, line by line.
pub struct Grammar {
    scope_name: String,
    initial_language: u32,
    inner: Mutex<GrammarInner>,
}

impl Grammar {
    pub(crate) fn new(
        scope_name: &str,
        raw: Arc<RawGrammar>,
        shared: Arc<RegistryShared>,
        initial_language: u32,
        embedded_languages: &[(String, u32)],
        token_types: &[(String, StandardTokenType)],
        theme: Arc<dyn ThemeProvider>,
    ) -> Self {
        let mut matchers = Vec::new();
        for (selector, token_type) in token_types {
            for m in create_matchers(selector) {
                matchers.push(TokenTypeMatcher {
                    matcher: m.matcher,
                    token_type: *token_type,
                });
            }
        }
        Self {
            scope_name: scope_name.to_string(),
            initial_language,
            inner: Mutex::new(GrammarInner {
                raw,
                shared,
                compiled: None,
                scopes: ScopeContext {
                    provider: BasicScopeAttributesProvider::new(
                        initial_language,
                        embedded_languages,
                    ),
                    theme,
                },
                token_type_matchers: matchers,
            }),
        }
    }

    /// The root scope name of the grammar, for example `source.rust`.
    #[must_use]
    pub fn scope_name(&self) -> &str {
        &self.scope_name
    }

    /// The encoded language id the grammar's tokens start with.
    #[must_use]
    pub fn initial_language(&self) -> u32 {
        self.initial_language
    }

    /// The initial state (`INITIAL`).
    #[must_use]
    pub fn initial_state(&self) -> Arc<StateStack> {
        StateStack::initial()
    }

    /// Replace the theme provider. States produced earlier keep the old attributes, so callers
    /// re-tokenize after a theme change.
    pub fn set_theme(&self, theme: Arc<dyn ThemeProvider>) {
        self.lock().scopes.theme = theme;
    }

    fn lock(&self) -> MutexGuard<'_, GrammarInner> {
        // A panic while tokenizing leaves the grammar usable: it only caches.
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `tokenizeLine`: tokens with scope names. `line` has no line terminator.
    #[must_use]
    pub fn tokenize_line(
        &self,
        line: &str,
        prev_state: &Arc<StateStack>,
        time_limit: Option<TimeLimit>,
    ) -> TokenizeLineResult {
        let mut guard = self.lock();
        let (tokens, stack, stopped_early) = guard.tokenize(line, prev_state, false, time_limit);
        match tokens {
            Tokens::Scoped(tokens) => TokenizeLineResult {
                tokens,
                rule_stack: stack,
                stopped_early,
            },
            Tokens::Binary(_) => unreachable!("scope mode was requested"),
        }
    }

    /// `tokenizeLine2`: tokens in the binary format, with encoded metadata.
    #[must_use]
    pub fn tokenize_line2(
        &self,
        line: &str,
        prev_state: &Arc<StateStack>,
        time_limit: Option<TimeLimit>,
    ) -> TokenizeLineResult2 {
        let mut guard = self.lock();
        let (tokens, stack, stopped_early) = guard.tokenize(line, prev_state, true, time_limit);
        match tokens {
            Tokens::Binary(tokens) => TokenizeLineResult2 {
                tokens,
                rule_stack: stack,
                stopped_early,
            },
            Tokens::Scoped(_) => unreachable!("binary mode was requested"),
        }
    }
}

enum Tokens {
    Scoped(Vec<Token>),
    Binary(Vec<u32>),
}

impl GrammarInner {
    /// First use: compile the root rule and everything it includes, and collect injections.
    /// Loading external grammars happens here, so that rule ids are deterministic.
    fn ensure_compiled(&mut self) {
        if self.compiled.is_some() {
            return;
        }
        let root = Inited::new(self.raw.clone(), None);
        let mut compiler = Compiler::new(&self.shared);
        let (root_id, injections) = compiler.compile_root(&root);
        self.compiled = Some(Compiled {
            table: compiler.table,
            root_id,
            injections,
        });
    }

    fn tokenize(
        &mut self,
        line: &str,
        prev_state: &Arc<StateStack>,
        emit_binary: bool,
        time_limit: Option<TimeLimit>,
    ) -> (Tokens, Arc<StateStack>, bool) {
        self.ensure_compiled();
        let compiled = self.compiled.as_mut().expect("compiled above");

        let is_first_line;
        let prev_state = if prev_state.is_initial() {
            is_first_line = true;
            let raw_default = self.scopes.provider.default_attributes();
            let default_style = self.scopes.theme.defaults();
            let default_metadata = encoded::set(
                0,
                raw_default.language_id,
                raw_default.token_type,
                default_style.font_style,
                default_style.foreground_id,
                default_style.background_id,
            );
            let root_scope = compiled
                .table
                .get(compiled.root_id)
                .get_name(None, None)
                .unwrap_or_else(|| "unknown".to_string());
            let scope_list = self.scopes.create_root(&root_scope, default_metadata);
            StateStack::new(
                None,
                compiled.root_id,
                None,
                None,
                false,
                None,
                Some(scope_list.clone()),
                Some(scope_list),
            )
        } else {
            is_first_line = false;
            prev_state.reset();
            prev_state.clone()
        };

        let mut line_text = String::with_capacity(line.len() + 1);
        line_text.push_str(line);
        line_text.push('\n');
        let line_length = line_text.len();

        let mut handler = LineTokens::new(emit_binary, &line_text, &self.token_type_matchers);
        let mut engine = Engine {
            table: &mut compiled.table,
            scopes: &mut self.scopes,
            injections: &compiled.injections,
            line_id: 0,
        };
        let (stack, stopped_early) = tokenize_string(
            &mut engine,
            &line_text,
            is_first_line,
            0,
            prev_state,
            &mut handler,
            true,
            time_limit,
        );
        let tokens = if emit_binary {
            Tokens::Binary(handler.binary_result(&stack, line_length))
        } else {
            Tokens::Scoped(handler.scoped_result(&stack, line_length, line.len()))
        };
        (tokens, stack, stopped_early)
    }
}
