// Ported from vscode-textmate `src/matcher.ts` (MIT, Copyright (c) Microsoft Corporation), at
// commit faa1ee7b. The closure-based matchers of the original are an expression tree here.

//! The `TextMate` scope-selector language: `a.b c`, `-`, `|`, `,`, parentheses and the `L:`/`R:`
//! priority prefixes.

use std::sync::Arc;

/// A parsed selector expression.
#[derive(Clone, Debug)]
pub(crate) enum Selector {
    /// All identifiers must match scopes of the stack, in order (`a b` = `a` then `b`).
    Names(Vec<String>),
    /// `-x`
    Not(Option<Box<Selector>>),
    /// A conjunction (space separated operands). An empty conjunction matches everything.
    And(Vec<Selector>),
    /// A disjunction (`|` or `,` inside parentheses).
    Or(Vec<Selector>),
}

impl Selector {
    pub(crate) fn matches(&self, scopes: &[Arc<str>]) -> bool {
        match self {
            Selector::Names(identifiers) => name_matcher(identifiers, scopes),
            Selector::Not(inner) => match inner {
                Some(e) => !e.matches(scopes),
                None => false,
            },
            Selector::And(all) => all.iter().all(|m| m.matches(scopes)),
            Selector::Or(any) => any.iter().any(|m| m.matches(scopes)),
        }
    }
}

/// `nameMatcher` of grammar.ts: every identifier must match a scope, scanning left to right.
fn name_matcher(identifiers: &[String], scopes: &[Arc<str>]) -> bool {
    if scopes.len() < identifiers.len() {
        return false;
    }
    let mut last_index = 0;
    identifiers.iter().all(|identifier| {
        for (i, scope) in scopes.iter().enumerate().skip(last_index) {
            if scopes_are_matching(scope, identifier) {
                last_index = i + 1;
                return true;
            }
        }
        false
    })
}

fn scopes_are_matching(this_scope: &str, scope_name: &str) -> bool {
    if this_scope.is_empty() {
        return false;
    }
    if this_scope == scope_name {
        return true;
    }
    let len = scope_name.len();
    this_scope.len() > len
        && this_scope.starts_with(scope_name)
        && this_scope.as_bytes()[len] == b'.'
}

/// A matcher with its injection priority: -1 for `L:`, 1 for `R:`, 0 otherwise.
#[derive(Clone, Debug)]
pub(crate) struct MatcherWithPriority {
    pub matcher: Selector,
    pub priority: i8,
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `/([LR]:|[\w\.:][\w\.:\-]*|[\,\|\-\(\)])/g`, as a list of tokens.
fn tokenize(input: &str) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (b == b'L' || b == b'R') && bytes.get(i + 1) == Some(&b':') {
            tokens.push(&input[i..i + 2]);
            i += 2;
        } else if is_word(b) || b == b'.' || b == b':' {
            let mut j = i + 1;
            while j < bytes.len() && (is_word(bytes[j]) || matches!(bytes[j], b'.' | b':' | b'-')) {
                j += 1;
            }
            tokens.push(&input[i..j]);
            i = j;
        } else if matches!(b, b',' | b'|' | b'-' | b'(' | b')') {
            tokens.push(&input[i..=i]);
            i += 1;
        } else {
            // Unmatched characters are skipped (the regex `exec` loop finds the next match).
            i += input[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    tokens
}

/// `isIdentifier`: any token that is not one of the punctuation tokens.
fn is_identifier(token: Option<&str>) -> bool {
    match token {
        Some(t) => !matches!(t, "," | "|" | "-" | "(" | ")"),
        None => false,
    }
}

struct Parser<'a> {
    tokens: Vec<&'a str>,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn token(&self) -> Option<&'a str> {
        self.tokens.get(self.pos).copied()
    }
    fn next(&mut self) {
        self.pos += 1;
    }

    fn parse_operand(&mut self) -> Option<Selector> {
        let token = self.token();
        if token == Some("-") {
            self.next();
            let inner = self.parse_operand();
            return Some(Selector::Not(inner.map(Box::new)));
        }
        if token == Some("(") {
            self.next();
            let inner = self.parse_inner_expression();
            if self.token() == Some(")") {
                self.next();
            }
            return Some(inner);
        }
        if is_identifier(token) {
            let mut identifiers = Vec::new();
            while is_identifier(self.token()) {
                identifiers.push(self.token().unwrap_or_default().to_string());
                self.next();
            }
            return Some(Selector::Names(identifiers));
        }
        None
    }

    fn parse_conjunction(&mut self) -> Selector {
        let mut matchers = Vec::new();
        while let Some(m) = self.parse_operand() {
            matchers.push(m);
        }
        Selector::And(matchers)
    }

    fn parse_inner_expression(&mut self) -> Selector {
        let mut matchers = Vec::new();
        loop {
            matchers.push(self.parse_conjunction());
            if matches!(self.token(), Some("|" | ",")) {
                while matches!(self.token(), Some("|" | ",")) {
                    self.next();
                }
            } else {
                break;
            }
        }
        Selector::Or(matchers)
    }
}

/// `createMatchers`: parse a comma separated list of selectors with optional priorities.
pub(crate) fn create_matchers(selector: &str) -> Vec<MatcherWithPriority> {
    let mut results = Vec::new();
    let mut parser = Parser {
        tokens: tokenize(selector),
        pos: 0,
    };
    while parser.token().is_some() {
        let mut priority = 0;
        if let Some(t) = parser.token()
            && t.len() == 2
            && t.as_bytes()[1] == b':'
        {
            match t.as_bytes()[0] {
                b'R' => priority = 1,
                b'L' => priority = -1,
                _ => {} // "Unknown priority" is only logged upstream.
            }
            parser.next();
        }
        let matcher = parser.parse_conjunction();
        results.push(MatcherWithPriority { matcher, priority });
        if parser.token() != Some(",") {
            break;
        }
        parser.next();
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    fn any_matches(expression: &str, input: &[&str]) -> bool {
        let scopes: Vec<Arc<str>> = input.iter().map(|s| Arc::from(*s)).collect();
        create_matchers(expression)
            .iter()
            .any(|m| m.matcher.matches(&scopes))
    }

    // The cases of vscode-textmate's `matcher.test.ts`.
    #[test]
    fn vscode_textmate_matcher_cases() {
        let cases: &[(&str, &[&str], bool)] = &[
            ("foo", &["foo"], true),
            ("foo", &["bar"], false),
            ("- foo", &["foo"], false),
            ("- foo", &["bar"], true),
            ("- - foo", &["bar"], false),
            ("bar foo", &["foo"], false),
            ("bar foo", &["bar"], false),
            ("bar foo", &["bar", "foo"], true),
            ("bar - foo", &["bar"], true),
            ("bar - foo", &["foo", "bar"], false),
            ("bar - foo", &["foo"], false),
            ("bar, foo", &["foo"], true),
            ("bar, foo", &["bar"], true),
            ("bar, foo", &["bar", "foo"], true),
            ("bar, -foo", &["bar", "foo"], true),
            ("bar, -foo", &["yo"], true),
            ("bar, -foo", &["foo"], false),
            ("(foo)", &["foo"], true),
            ("(foo - bar)", &["foo"], true),
            ("(foo - bar)", &["foo", "bar"], false),
            ("foo bar - (yo man)", &["foo", "bar"], true),
            ("foo bar - (yo man)", &["foo", "bar", "yo"], true),
            ("foo bar - (yo man)", &["foo", "bar", "yo", "man"], false),
            ("foo bar - (yo | man)", &["foo", "bar", "yo", "man"], false),
            ("foo bar - (yo | man)", &["foo", "bar", "yo"], false),
            (
                "R:text.html - (comment.block, text.html source)",
                &["text.html", "bar", "source"],
                false,
            ),
            (
                "text.html.php - (meta.embedded | meta.tag), L:text.html.php meta.tag, L:source.js.embedded.html",
                &["text.html.php", "bar", "source.js"],
                true,
            ),
        ];
        for (expression, input, expected) in cases {
            assert_eq!(
                any_matches(expression, input),
                *expected,
                "{expression} {input:?}"
            );
        }
    }

    #[test]
    fn scope_prefixes_match_on_dot_boundaries() {
        assert!(any_matches("foo", &["foo.bar"]));
        assert!(!any_matches("foo", &["foobar"]));
    }

    #[test]
    fn priorities_and_lists() {
        let m = create_matchers("L:a, R:b c, d");
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].priority, -1);
        assert_eq!(m[1].priority, 1);
        assert_eq!(m[2].priority, 0);
    }
}
