// Ported from vscode-textmate `src/grammar/grammar.ts` (AttributedScopeStack, StateStackImpl),
// `src/grammar/basicScopesAttributeProvider.ts` and the `ScopeStack`/`StyleAttributes` parts of
// `src/theme.ts` (MIT, Copyright (c) Microsoft Corporation), at commit faa1ee7b.

//! Scope stacks with token metadata, and the rule-stack states that tokenization threads from
//! one line to the next.
//!
//! One node type serves as vscode-textmate's `ScopeStack` and `AttributedScopeStack`, which
//! always have the same shape. States are immutable and shared by `Arc`, with a structural
//! `Eq` and `Hash` (the basis of the convergence rule).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::encoded::{self, StandardTokenType};

fn mix(h: u64, x: u64) -> u64 {
    (h.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95)
}

fn hash_str(mut h: u64, s: &str) -> u64 {
    for &b in s.as_bytes() {
        h = mix(h, u64::from(b));
    }
    mix(h, s.len() as u64)
}

/// What a theme says about one scope path (`StyleAttributes`). Ids index the theme's color map;
/// 0 means "not set".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleAttributes {
    pub font_style: i32,
    pub foreground_id: u32,
    pub background_id: u32,
}

/// A scope path as seen by a theme: the newest scope and its parents.
#[derive(Clone, Copy)]
pub struct ScopePath<'a> {
    name: &'a str,
    parent: Option<&'a AttributedScopeStack>,
}

impl<'a> ScopePath<'a> {
    /// The leaf scope name (`ScopeStack.scopeName`).
    #[must_use]
    pub fn scope_name(&self) -> &'a str {
        self.name
    }
    /// The parent scopes (`ScopeStack.parent`), root last.
    #[must_use]
    pub fn parent(&self) -> Option<&'a AttributedScopeStack> {
        self.parent
    }
}

/// Resolves scope paths to styles. The theme implementation arrives with themes; until then
/// [`NoTheme`] gives every token the default style.
pub trait ThemeProvider: Send + Sync {
    /// `Theme.match`: the style for a scope path, or `None` if no rule matches.
    fn theme_match(&self, path: ScopePath<'_>) -> Option<StyleAttributes>;
    /// `Theme.getDefaults`.
    fn defaults(&self) -> StyleAttributes;
}

/// An empty theme: no rules, default foreground and background color ids.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoTheme;

impl ThemeProvider for NoTheme {
    fn theme_match(&self, _path: ScopePath<'_>) -> Option<StyleAttributes> {
        None
    }
    fn defaults(&self) -> StyleAttributes {
        StyleAttributes {
            font_style: encoded::font_style::NONE,
            foreground_id: encoded::DEFAULT_FOREGROUND_ID,
            background_id: encoded::DEFAULT_BACKGROUND_ID,
        }
    }
}

/// A scope with its parents and the encoded metadata of the token text inside it.
#[derive(Debug)]
pub struct AttributedScopeStack {
    parent: Option<Arc<AttributedScopeStack>>,
    name: Arc<str>,
    token_attributes: u32,
    hash: u64,
}

impl AttributedScopeStack {
    fn new(parent: Option<Arc<AttributedScopeStack>>, name: Arc<str>, attrs: u32) -> Arc<Self> {
        let mut h = parent.as_ref().map_or(0, |p| p.hash);
        h = hash_str(h, &name);
        h = mix(h, u64::from(attrs));
        Arc::new(Self {
            parent,
            name,
            token_attributes: attrs,
            hash: h,
        })
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
    #[must_use]
    pub fn parent(&self) -> Option<&Arc<AttributedScopeStack>> {
        self.parent.as_ref()
    }
    #[must_use]
    pub fn token_attributes(&self) -> u32 {
        self.token_attributes
    }

    /// The scope names from the root to this scope (`getScopeNames`).
    #[must_use]
    pub fn scope_names(&self) -> Vec<Arc<str>> {
        let mut out = vec![self.name.clone()];
        let mut cur = self.parent.as_ref();
        while let Some(n) = cur {
            out.push(n.name.clone());
            cur = n.parent.as_ref();
        }
        out.reverse();
        out
    }

    /// `AttributedScopeStack.equals`: equal scope names and metadata along the whole chain.
    #[must_use]
    pub fn equals(a: Option<&Arc<Self>>, b: Option<&Arc<Self>>) -> bool {
        let (mut a, mut b) = (a, b);
        loop {
            match (a, b) {
                (None, None) => return true,
                (Some(x), Some(y)) => {
                    if Arc::ptr_eq(x, y) {
                        return true;
                    }
                    if x.name != y.name || x.token_attributes != y.token_attributes {
                        return false;
                    }
                    a = x.parent.as_ref();
                    b = y.parent.as_ref();
                }
                _ => return false,
            }
        }
    }
}

/// Language and token type derived from a scope name, before the theme is applied.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BasicScopeAttributes {
    pub language_id: u32,
    pub token_type: Option<StandardTokenType>,
}

/// Port of `BasicScopeAttributesProvider`: maps scope names to embedded languages and
/// standard token types, with a cache.
pub(crate) struct BasicScopeAttributesProvider {
    default: BasicScopeAttributes,
    /// Embedded language scopes, sorted so that longer names come first.
    embedded: Vec<(String, u32)>,
    cache: HashMap<String, BasicScopeAttributes>,
}

impl BasicScopeAttributesProvider {
    pub(crate) fn new(initial_language: u32, embedded_languages: &[(String, u32)]) -> Self {
        let mut embedded = embedded_languages.to_vec();
        // `escapedScopes.sort(); escapedScopes.reverse();`
        embedded.sort_by(|a, b| b.0.cmp(&a.0));
        embedded.dedup_by(|a, b| a.0 == b.0);
        Self {
            default: BasicScopeAttributes {
                language_id: initial_language,
                token_type: None,
            },
            embedded,
            cache: HashMap::new(),
        }
    }

    pub(crate) fn default_attributes(&self) -> BasicScopeAttributes {
        self.default
    }

    pub(crate) fn get(&mut self, scope: &str) -> BasicScopeAttributes {
        if let Some(a) = self.cache.get(scope) {
            return *a;
        }
        let a = BasicScopeAttributes {
            language_id: self.scope_to_language(scope),
            token_type: to_standard_token_type(scope),
        };
        self.cache.insert(scope.to_string(), a);
        a
    }

    /// `^((a)|(b))($|\.)`: the first listed scope that is a prefix on a dot boundary.
    fn scope_to_language(&self, scope: &str) -> u32 {
        for (name, id) in &self.embedded {
            if scope.starts_with(name.as_str())
                && (scope.len() == name.len() || scope.as_bytes()[name.len()] == b'.')
            {
                return *id;
            }
        }
        0
    }
}

/// `/\b(comment|string|regex|meta\.embedded)\b/`: the leftmost occurrence decides.
fn to_standard_token_type(scope: &str) -> Option<StandardTokenType> {
    const ALTERNATIVES: [(&str, StandardTokenType); 4] = [
        ("comment", StandardTokenType::Comment),
        ("string", StandardTokenType::String),
        ("regex", StandardTokenType::RegEx),
        ("meta.embedded", StandardTokenType::Other),
    ];
    let bytes = scope.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for i in 0..bytes.len() {
        if i > 0 && is_word(bytes[i - 1]) {
            continue;
        }
        for (text, ty) in ALTERNATIVES {
            if bytes[i..].starts_with(text.as_bytes()) {
                let end = i + text.len();
                if end == bytes.len() || !is_word(bytes[end]) {
                    return Some(ty);
                }
            }
        }
    }
    None
}

/// Everything needed to create attributed scopes: language/token-type lookup and the theme.
pub(crate) struct ScopeContext {
    pub provider: BasicScopeAttributesProvider,
    pub theme: Arc<dyn ThemeProvider>,
}

impl ScopeContext {
    fn merge_attributes(
        existing: u32,
        basic: BasicScopeAttributes,
        style: Option<StyleAttributes>,
    ) -> u32 {
        let (font, fg, bg) = match style {
            Some(s) => (s.font_style, s.foreground_id, s.background_id),
            None => (encoded::font_style::NOT_SET, 0, 0),
        };
        encoded::set(existing, basic.language_id, basic.token_type, font, fg, bg)
    }

    /// `createRootAndLookUpScopeName`.
    pub(crate) fn create_root(
        &mut self,
        scope: &str,
        default_metadata: u32,
    ) -> Arc<AttributedScopeStack> {
        let basic = self.provider.get(scope);
        let style = self.theme.theme_match(ScopePath {
            name: scope,
            parent: None,
        });
        let attrs = Self::merge_attributes(default_metadata, basic, style);
        AttributedScopeStack::new(None, Arc::from(scope), attrs)
    }

    /// `pushAttributed`: push one scope name, or several separated by spaces.
    pub(crate) fn push_attributed(
        &mut self,
        target: &Arc<AttributedScopeStack>,
        scope_path: Option<&str>,
    ) -> Arc<AttributedScopeStack> {
        let Some(path) = scope_path else {
            return target.clone();
        };
        if !path.contains(' ') {
            return self.push_one(target, path);
        }
        let mut result = target.clone();
        for scope in path.split(' ') {
            result = self.push_one(&result, scope);
        }
        result
    }

    fn push_one(
        &mut self,
        target: &Arc<AttributedScopeStack>,
        scope: &str,
    ) -> Arc<AttributedScopeStack> {
        let basic = self.provider.get(scope);
        let style = self.theme.theme_match(ScopePath {
            name: scope,
            parent: Some(target),
        });
        let attrs = Self::merge_attributes(target.token_attributes, basic, style);
        AttributedScopeStack::new(Some(target.clone()), Arc::from(scope), attrs)
    }
}

const NO_POS: usize = usize::MAX;

/// A "pushed" rule on the stack. Immutable except for two per-line scratch positions.
#[derive(Debug)]
pub struct StateStack {
    parent: Option<Arc<StateStack>>,
    rule_id: u32,
    /// Where on the current line this state was pushed (endless-loop detection). Meaningless
    /// across lines. Atomics, because states are shared between threads.
    enter_pos: AtomicUsize,
    /// The anchor position when this state was pushed. Meaningless across lines.
    anchor_pos: AtomicUsize,
    begin_rule_captured_eol: bool,
    end_rule: Option<Arc<str>>,
    name_scopes: Option<Arc<AttributedScopeStack>>,
    content_name_scopes: Option<Arc<AttributedScopeStack>>,
    depth: u32,
    /// Hash of (rule id, end rule) along the parent chain.
    structural_hash: u64,
}

fn pos_to_atomic(p: Option<usize>) -> AtomicUsize {
    AtomicUsize::new(p.unwrap_or(NO_POS))
}

fn pos_from_atomic(a: &AtomicUsize) -> Option<usize> {
    let v = a.load(Ordering::Relaxed);
    (v != NO_POS).then_some(v)
}

impl StateStack {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        parent: Option<Arc<StateStack>>,
        rule_id: u32,
        enter_pos: Option<usize>,
        anchor_pos: Option<usize>,
        begin_rule_captured_eol: bool,
        end_rule: Option<Arc<str>>,
        name_scopes: Option<Arc<AttributedScopeStack>>,
        content_name_scopes: Option<Arc<AttributedScopeStack>>,
    ) -> Arc<Self> {
        let depth = parent.as_ref().map_or(1, |p| p.depth + 1);
        let mut h = parent.as_ref().map_or(0, |p| p.structural_hash);
        h = mix(h, u64::from(rule_id));
        h = match &end_rule {
            Some(e) => hash_str(mix(h, 1), e),
            None => mix(h, 0),
        };
        Arc::new(Self {
            parent,
            rule_id,
            enter_pos: pos_to_atomic(enter_pos),
            anchor_pos: pos_to_atomic(anchor_pos),
            begin_rule_captured_eol,
            end_rule,
            name_scopes,
            content_name_scopes,
            depth,
            structural_hash: h,
        })
    }

    /// The initial state (vscode-textmate's `INITIAL`, `StateStackImpl.NULL`).
    #[must_use]
    pub fn initial() -> Arc<Self> {
        Self::new(None, 0, Some(0), Some(0), false, None, None, None)
    }

    /// True for the initial state.
    #[must_use]
    pub fn is_initial(&self) -> bool {
        self.parent.is_none() && self.rule_id == 0 && self.name_scopes.is_none()
    }

    #[must_use]
    pub fn depth(&self) -> u32 {
        self.depth
    }

    pub(crate) fn parent(&self) -> Option<&Arc<StateStack>> {
        self.parent.as_ref()
    }
    pub(crate) fn rule_id(&self) -> u32 {
        self.rule_id
    }
    pub(crate) fn end_rule(&self) -> Option<&Arc<str>> {
        self.end_rule.as_ref()
    }
    pub(crate) fn begin_rule_captured_eol(&self) -> bool {
        self.begin_rule_captured_eol
    }
    pub(crate) fn name_scopes(&self) -> Option<&Arc<AttributedScopeStack>> {
        self.name_scopes.as_ref()
    }
    pub(crate) fn content_name_scopes(&self) -> Option<&Arc<AttributedScopeStack>> {
        self.content_name_scopes.as_ref()
    }
    pub(crate) fn enter_pos(&self) -> Option<usize> {
        pos_from_atomic(&self.enter_pos)
    }
    pub(crate) fn anchor_pos(&self) -> Option<usize> {
        pos_from_atomic(&self.anchor_pos)
    }

    /// `reset`: forget the per-line positions of this state and its parents.
    pub(crate) fn reset(&self) {
        let mut el = Some(self);
        while let Some(s) = el {
            s.enter_pos.store(NO_POS, Ordering::Relaxed);
            s.anchor_pos.store(NO_POS, Ordering::Relaxed);
            el = s.parent.as_deref();
        }
    }

    pub(crate) fn push(
        self: &Arc<Self>,
        rule_id: u32,
        enter_pos: Option<usize>,
        anchor_pos: Option<usize>,
        begin_rule_captured_eol: bool,
        end_rule: Option<Arc<str>>,
        name_scopes: Option<Arc<AttributedScopeStack>>,
        content_name_scopes: Option<Arc<AttributedScopeStack>>,
    ) -> Arc<Self> {
        Self::new(
            Some(self.clone()),
            rule_id,
            enter_pos,
            anchor_pos,
            begin_rule_captured_eol,
            end_rule,
            name_scopes,
            content_name_scopes,
        )
    }

    /// `safePop`: the parent, or this state at the root.
    pub(crate) fn safe_pop(self: &Arc<Self>) -> Arc<Self> {
        self.parent.clone().unwrap_or_else(|| self.clone())
    }

    pub(crate) fn with_content_name_scopes(
        self: &Arc<Self>,
        content: &Arc<AttributedScopeStack>,
    ) -> Arc<Self> {
        if self
            .content_name_scopes
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(c, content))
        {
            return self.clone();
        }
        Self::new(
            self.parent.clone(),
            self.rule_id,
            self.enter_pos(),
            self.anchor_pos(),
            self.begin_rule_captured_eol,
            self.end_rule.clone(),
            self.name_scopes.clone(),
            Some(content.clone()),
        )
    }

    pub(crate) fn with_end_rule(self: &Arc<Self>, end_rule: &str) -> Arc<Self> {
        if self.end_rule.as_deref() == Some(end_rule) {
            return self.clone();
        }
        Self::new(
            self.parent.clone(),
            self.rule_id,
            self.enter_pos(),
            self.anchor_pos(),
            self.begin_rule_captured_eol,
            Some(Arc::from(end_rule)),
            self.name_scopes.clone(),
            self.content_name_scopes.clone(),
        )
    }

    /// `hasSameRuleAs`: used to detect endless loops.
    pub(crate) fn has_same_rule_as(&self, other: &StateStack) -> bool {
        let mut el = Some(self);
        while let Some(s) = el {
            if s.enter_pos() != other.enter_pos() {
                break;
            }
            if s.rule_id == other.rule_id {
                return true;
            }
            el = s.parent.as_deref();
        }
        false
    }

    fn structural_equals(a: &StateStack, b: &StateStack) -> bool {
        let (mut a, mut b) = (Some(a), Some(b));
        loop {
            match (a, b) {
                (None, None) => return true,
                (Some(x), Some(y)) => {
                    if std::ptr::eq(x, y) {
                        return true;
                    }
                    if x.depth != y.depth || x.rule_id != y.rule_id || x.end_rule != y.end_rule {
                        return false;
                    }
                    a = x.parent.as_deref();
                    b = y.parent.as_deref();
                }
                _ => return false,
            }
        }
    }
}

impl PartialEq for StateStack {
    fn eq(&self, other: &Self) -> bool {
        if std::ptr::eq(self, other) {
            return true;
        }
        Self::structural_equals(self, other)
            && AttributedScopeStack::equals(
                self.content_name_scopes.as_ref(),
                other.content_name_scopes.as_ref(),
            )
    }
}

impl Eq for StateStack {}

impl Hash for StateStack {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.structural_hash);
        state.write_u64(self.content_name_scopes.as_ref().map_or(0, |s| s.hash));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_type_regexp() {
        assert_eq!(
            to_standard_token_type("comment.block.ts"),
            Some(StandardTokenType::Comment)
        );
        assert_eq!(
            to_standard_token_type("string.quoted"),
            Some(StandardTokenType::String)
        );
        assert_eq!(
            to_standard_token_type("meta.embedded.block"),
            Some(StandardTokenType::Other)
        );
        assert_eq!(to_standard_token_type("strings.x"), None);
        assert_eq!(to_standard_token_type("source.ts"), None);
        assert_eq!(
            to_standard_token_type("punctuation.definition.string.begin"),
            Some(StandardTokenType::String)
        );
    }

    #[test]
    fn embedded_language_lookup() {
        let p = BasicScopeAttributesProvider::new(
            1,
            &[
                ("meta.embedded.block.java".to_string(), 5),
                ("meta.embedded.block.javascript".to_string(), 6),
            ],
        );
        assert_eq!(p.scope_to_language("meta.embedded.block.javascript.x"), 6);
        assert_eq!(p.scope_to_language("meta.embedded.block.java"), 5);
        assert_eq!(p.scope_to_language("meta.embedded.block.javax"), 0);
    }
}
