// Ported from VS Code `src/vs/base/common/glob.ts` (`parseRegExp`, `splitGlobAware`,
// `starsToRegExp`; MIT, Copyright (c) Microsoft Corporation), 1.149.0.

//! VS Code's glob subset: `*`, `**`, `?`, `{a,b}` and `[…]`/`[!…]`, matched case-insensitively
//! by a small backtracking matcher.
//!
//! `glob.ts` turns a pattern into a regular expression, with fast paths for trivial patterns
//! (`**/*.ext`, `**/name`, `a/b`). Those fast paths accept the same paths as the general
//! translation, so only the general translation is ported.

/// A compiled glob.
#[derive(Debug)]
pub struct Glob {
    nodes: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    /// A literal character (already lower-cased).
    Lit(char),
    /// `?`: one character except `/` and `\`.
    AnyOne,
    /// `*`: any run of characters except `/` and `\`.
    Star,
    /// `[…]`.
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
    /// A path separator, `/` or `\`.
    Sep,
    /// `**`: any number of path segments. `last` adds the `/name` tail form.
    Globstar { last: bool },
    /// `{a,b}`: alternatives, each a full glob.
    Alt(Vec<Vec<Node>>),
    /// A pattern made only of globstars: anything.
    Any,
}

#[derive(Debug)]
enum ClassItem {
    Ch(char),
    Range(char, char),
}

#[derive(Clone, Copy, PartialEq)]
enum Bracket {
    Negate,
    Hyphen,
    Ch(char),
}

const GLOBSTAR: &str = "**";

fn is_sep(c: char) -> bool {
    c == '/' || c == '\\'
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// `splitGlobAware`.
fn split_glob_aware(pattern: &str, split: char) -> Vec<String> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let mut segments = Vec::new();
    let (mut in_braces, mut in_brackets) = (false, false);
    let mut cur = String::new();
    for c in pattern.chars() {
        if c == split && !in_braces && !in_brackets {
            segments.push(std::mem::take(&mut cur));
            continue;
        }
        match c {
            '{' => in_braces = true,
            '}' => in_braces = false,
            '[' => in_brackets = true,
            ']' => in_brackets = false,
            _ => {}
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        segments.push(cur);
    }
    segments
}

/// The class `[` + the translated bracket text + `]`. `None` for a reversed range, which is a
/// syntax error in the regular expression `glob.ts` builds (the whole pattern then never matches).
fn build_class(items: &[Bracket]) -> Option<Node> {
    let (negated, rest) = match items.split_first() {
        Some((Bracket::Negate, rest)) => (true, rest),
        _ => (false, items),
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            Bracket::Ch(a) => {
                if i + 2 < rest.len()
                    && rest[i + 1] == Bracket::Hyphen
                    && let Bracket::Ch(b) = rest[i + 2]
                {
                    if lower(a) > lower(b) {
                        return None;
                    }
                    out.push(ClassItem::Range(lower(a), lower(b)));
                    i += 3;
                    continue;
                }
                out.push(ClassItem::Ch(lower(a)));
            }
            // A hyphen that does not sit between two characters is a literal.
            Bracket::Hyphen => out.push(ClassItem::Ch('-')),
            Bracket::Negate => out.push(ClassItem::Ch('^')),
        }
        i += 1;
    }
    Some(Node::Class {
        negated,
        items: out,
    })
}

/// `parseRegExp`.
fn parse_nodes(pattern: &str) -> Option<Vec<Node>> {
    if pattern.is_empty() {
        return Some(Vec::new());
    }
    let segments = split_glob_aware(pattern, '/');
    if segments.iter().all(|s| s == GLOBSTAR) {
        return Some(vec![Node::Any]);
    }
    let mut nodes = Vec::new();
    let mut previous_was_globstar = false;
    for (index, segment) in segments.iter().enumerate() {
        if segment == GLOBSTAR {
            if previous_was_globstar {
                continue;
            }
            nodes.push(Node::Globstar {
                last: index == segments.len() - 1,
            });
        } else {
            let (mut in_braces, mut brace_val) = (false, String::new());
            let (mut in_brackets, mut bracket): (bool, Vec<Bracket>) = (false, Vec::new());
            for c in segment.chars() {
                if c != '}' && in_braces {
                    brace_val.push(c);
                    continue;
                }
                // `]` is only a literal as the first character of a bracket.
                if in_brackets && (c != ']' || bracket.is_empty()) {
                    match c {
                        '-' => bracket.push(Bracket::Hyphen),
                        '^' | '!' if bracket.is_empty() => bracket.push(Bracket::Negate),
                        // A path separator is not allowed inside a character range.
                        '/' => {}
                        _ => bracket.push(Bracket::Ch(c)),
                    }
                    continue;
                }
                match c {
                    '{' => in_braces = true,
                    '[' => in_brackets = true,
                    '}' => {
                        let mut choices = Vec::new();
                        for choice in split_glob_aware(&brace_val, ',') {
                            choices.push(parse_nodes(&choice)?);
                        }
                        if choices.is_empty() {
                            choices.push(Vec::new());
                        }
                        nodes.push(Node::Alt(choices));
                        in_braces = false;
                        brace_val.clear();
                    }
                    ']' => {
                        nodes.push(build_class(&bracket)?);
                        in_brackets = false;
                        bracket.clear();
                    }
                    '?' => nodes.push(Node::AnyOne),
                    '*' => nodes.push(Node::Star),
                    _ => nodes.push(Node::Lit(lower(c))),
                }
            }
            // The slash this segment was split on, unless only a trailing globstar follows.
            if index + 1 < segments.len()
                && (segments[index + 1] != GLOBSTAR || index + 2 < segments.len())
            {
                nodes.push(Node::Sep);
            }
        }
        previous_was_globstar = segment == GLOBSTAR;
    }
    Some(nodes)
}

fn class_matches(negated: bool, items: &[ClassItem], c: char) -> bool {
    let hit = items.iter().any(|i| match i {
        ClassItem::Ch(x) => *x == c,
        ClassItem::Range(a, b) => *a <= c && c <= *b,
    });
    hit != negated
}

type Cont<'a> = &'a mut dyn FnMut(usize) -> bool;

/// Matches `nodes` at `pos`, calling `k` with the end position of each way it can match.
fn match_seq(nodes: &[Node], text: &[char], pos: usize, k: Cont<'_>) -> bool {
    let Some((node, rest)) = nodes.split_first() else {
        return k(pos);
    };
    let at = text.get(pos).copied();
    match node {
        Node::Lit(c) => at == Some(*c) && match_seq(rest, text, pos + 1, k),
        Node::AnyOne => at.is_some_and(|c| !is_sep(c)) && match_seq(rest, text, pos + 1, k),
        Node::Sep => at.is_some_and(is_sep) && match_seq(rest, text, pos + 1, k),
        Node::Class { negated, items } => {
            at.is_some_and(|c| class_matches(*negated, items, c))
                && match_seq(rest, text, pos + 1, k)
        }
        Node::Star => {
            let mut p = pos;
            loop {
                if match_seq(rest, text, p, k) {
                    return true;
                }
                if text.get(p).is_some_and(|c| !is_sep(*c)) {
                    p += 1;
                } else {
                    return false;
                }
            }
        }
        Node::Any => (pos..=text.len()).any(|p| match_seq(rest, text, p, k)),
        Node::Alt(choices) => choices
            .iter()
            .any(|choice| match_seq(choice, text, pos, &mut |p| match_seq(rest, text, p, k))),
        Node::Globstar { last } => globstar(*last, rest, text, pos, k),
    }
}

/// `(?:SEP|NOSEP+SEP[|SEP NOSEP+ when last])*?` followed by `rest`.
fn globstar(last: bool, rest: &[Node], text: &[char], pos: usize, k: Cont<'_>) -> bool {
    if match_seq(rest, text, pos, k) {
        return true;
    }
    let run = text[pos..].iter().take_while(|c| !is_sep(**c)).count();
    let sep_at = |p: usize| text.get(p).is_some_and(|c| is_sep(*c));
    // SEP
    if sep_at(pos) && globstar(last, rest, text, pos + 1, k) {
        return true;
    }
    // NOSEP+ SEP
    if run > 0 && sep_at(pos + run) && globstar(last, rest, text, pos + run + 1, k) {
        return true;
    }
    // SEP NOSEP+ (only for the last globstar)
    if last && sep_at(pos) {
        let after = text[pos + 1..].iter().take_while(|c| !is_sep(**c)).count();
        for n in 1..=after {
            if globstar(last, rest, text, pos + 1 + n, k) {
                return true;
            }
        }
    }
    false
}

impl Glob {
    /// Compiles `pattern` (trimmed first, as `glob.ts` does). `None` for an empty or invalid
    /// pattern, which matches nothing.
    #[must_use]
    pub fn new(pattern: &str) -> Option<Self> {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            return None;
        }
        Some(Self {
            nodes: parse_nodes(pattern)?,
        })
    }

    /// Whether the whole of `target` matches, ignoring case.
    #[must_use]
    pub fn is_match(&self, target: &str) -> bool {
        let text: Vec<char> = target.chars().map(lower).collect();
        match_seq(&self.nodes, &text, 0, &mut |p| p == text.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pattern: &str, target: &str) -> bool {
        Glob::new(pattern).is_some_and(|g| g.is_match(target))
    }

    #[test]
    fn star_and_question() {
        assert!(m("*.json", "a.json"));
        assert!(!m("*.json", "dir/a.json"));
        assert!(m("tsconfig.*.json", "tsconfig.base.json"));
        assert!(m("Dockerfile*", "dockerfile.dev"));
        assert!(m("a?c", "abc"));
        assert!(!m("a?c", "a/c"));
        assert!(!m("a?c", "ac"));
    }

    #[test]
    fn globstar() {
        assert!(m("**/*.json", "a.json"));
        assert!(m("**/*.json", "a/b/c.json"));
        assert!(m(
            "**/.github/hooks/*.json",
            "/home/u/proj/.github/hooks/x.json"
        ));
        assert!(m("**/.github/hooks/*.json", ".github/hooks/x.json"));
        assert!(!m("**/.github/hooks/*.json", "x/.github/hooks/sub/x.json"));
        assert!(m("a/**/b", "a/b"));
        assert!(m("a/**/b", "a/x/y/b"));
        assert!(!m("a/**/b", "ab"));
        assert!(m("a/**", "a/b/c"));
        assert!(m("a/**", "a"));
        assert!(m("**", "anything/at/all"));
        assert!(!m("a/**/b", "something/a/b"));
    }

    #[test]
    fn braces() {
        assert!(m("*.{ts,js}", "x.ts"));
        assert!(m("*.{ts,js}", "x.js"));
        assert!(!m("*.{ts,js}", "x.rs"));
        assert!(m("{**/a,**/b}/c", "z/b/c"));
    }

    #[test]
    fn brackets() {
        assert!(m("example.[0-9]", "example.5"));
        assert!(!m("example.[0-9]", "example.a"));
        assert!(m("example.[!0-9]", "example.a"));
        assert!(!m("example.[!0-9]", "example.5"));
        assert!(m("[abc]x", "bx"));
        assert!(m("a[-b]", "a-"));
        assert!(!m("a[z-a]", "a-"), "a reversed range never matches");
    }

    #[test]
    fn case_is_ignored() {
        assert!(m("*.JSON", "data.json"));
        assert!(m("Makefile", "makefile"));
    }
}
