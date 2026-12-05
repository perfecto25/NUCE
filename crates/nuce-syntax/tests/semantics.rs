//! Tokenization semantics beyond the vendored suites, and the tokenizer limits.

mod common;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::MemorySource;
use nuce_syntax::{LineTokenizer, Registry, TimeLimit};

fn hash_of<T: Hash>(t: &T) -> u64 {
    let mut h = DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn state_equality_enables_convergence() {
    let registry = Registry::builtin();
    let grammar = registry.grammar_for_scope("source.ts").unwrap();
    let start = grammar.initial_state();
    // Reach a non-trivial state (inside a block comment), twice, by separate runs.
    let a = grammar
        .tokenize_line("/* open comment", &start, None)
        .rule_stack;
    let b = grammar
        .tokenize_line("/* open comment", &start, None)
        .rule_stack;
    assert!(!Arc::ptr_eq(&a, &b));
    assert_eq!(a, b);
    assert_eq!(hash_of(&*a), hash_of(&*b));
    // The same line from equal start states ends in equal states.
    let a2 = grammar.tokenize_line("still comment", &a, None).rule_stack;
    let b2 = grammar.tokenize_line("still comment", &b, None).rule_stack;
    assert_eq!(a2, b2);
    assert_eq!(hash_of(&*a2), hash_of(&*b2));
    // Different states differ.
    assert_ne!(a, start);
    let closed = grammar.tokenize_line("*/", &a, None).rule_stack;
    assert_ne!(closed, a);
}

fn slow_grammar() -> Arc<nuce_syntax::Grammar> {
    // Rule 0 backtracks catastrophically on runs of `a` followed by `!`; rules 1 and 2 consume one
    // `x` or `y` (scopes that give different token types). Rule 0 is searched first and never
    // matches. The per-regex search cache remembers "no match" for the rest of the line, so the
    // slow scan is paid once: the tests use a time limit shorter than that one scan.
    let grammar = r#"{"scopeName":"source.slow","patterns":[
        {"match":"(?:a|aa)+$","name":"slow"},
        {"match":"x","name":"string.x"},
        {"match":"y","name":"comment.y"}]}"#;
    let mut src = MemorySource::default();
    src.grammars
        .insert("source.slow".into(), grammar.as_bytes().to_vec());
    Registry::new(vec![Arc::new(src)])
        .grammar_for_scope("source.slow")
        .unwrap()
}

/// A run length for which one scan of the slow pattern takes about 10 ms on this machine.
fn calibrate() -> usize {
    let re = onig::Regex::new("(?:a|aa)+$").unwrap();
    for n in 12..40 {
        let text = format!("{}!", "a".repeat(n));
        let t = Instant::now();
        let _ = re.search_with_param(
            &text,
            0,
            text.len(),
            onig::SearchOptions::SEARCH_OPTION_NONE,
            None,
            onig::MatchParam::default(),
        );
        if t.elapsed() >= Duration::from_millis(10) {
            return n;
        }
    }
    39
}

// spec: syntax-highlighting/tokenization-limits
#[test]
fn slow_line_stops_early() {
    let grammar = slow_grammar();
    let line = format!("{}{}!", "xy".repeat(100), "a".repeat(calibrate()));
    let tokenizer = LineTokenizer::new(grammar.clone())
        .with_time_limit(TimeLimit::new(Duration::from_millis(1)).checking_every(1));
    let start = tokenizer.initial_state();
    let t = Instant::now();
    let r = tokenizer.tokenize(&line, &start);
    let elapsed = t.elapsed();
    assert!(elapsed < Duration::from_millis(150), "took {elapsed:?}");
    assert!(r.stopped_early);
    assert!(
        Arc::ptr_eq(&r.end_state, &start),
        "end state is the start state"
    );
    // The tokens produced before the stop are kept: some, but not the whole line's worth.
    assert!(r.tokens.len() >= 2, "{:?}", r.tokens);
    // ...and the first one is the `x` token that was produced (string), not the root fallback
    // (which would be `Other`).
    assert_eq!(r.tokens[0], 0);
    assert_eq!(
        nuce_syntax::textmate::encoded::token_type(r.tokens[1]),
        nuce_syntax::textmate::encoded::StandardTokenType::String
    );
    // 200 alternating tokens would be 400 values; the stop came long before that.
    assert!(r.tokens.len() < 400, "{} values", r.tokens.len());
}

// spec: syntax-highlighting/tokenization-limits
#[test]
fn long_line_is_one_token() {
    let registry = Registry::builtin();
    let grammar = registry.grammar_for_scope("source.ts").unwrap();
    let tokenizer = LineTokenizer::new(grammar.clone());
    let start = tokenizer.initial_state();

    // `"` followed by 19,999 more characters: 20,000 UTF-16 code units.
    let long = format!("\"{}", "a".repeat(19_999));
    assert_eq!(long.encode_utf16().count(), 20_000);
    let r = tokenizer.tokenize(&long, &start);
    assert_eq!(r.tokens.len(), 2, "one token: {:?}", r.tokens);
    assert_eq!(r.tokens[0], 0);
    assert_eq!(
        r.tokens[1],
        nuce_syntax::textmate::encoded::null_token(grammar.initial_language())
    );
    assert!(Arc::ptr_eq(&r.end_state, &start), "state passes through");
    assert!(!r.stopped_early);

    // The next line tokenizes as if the long line were absent.
    let next = "const x = 1;";
    let after_long = tokenizer.tokenize(next, &r.end_state);
    let alone = tokenizer.tokenize(next, &start);
    assert_eq!(after_long.tokens, alone.tokens);
    assert_eq!(after_long.end_state, alone.end_state);

    // One code unit less is tokenized normally: an open block comment changes the state.
    let short = format!("/*{}", "a".repeat(19_997));
    assert_eq!(short.encode_utf16().count(), 19_999);
    assert_ne!(*tokenizer.tokenize(&short, &start).end_state, *start);
    let exactly = format!("/*{}", "a".repeat(19_998));
    assert!(Arc::ptr_eq(
        &tokenizer.tokenize(&exactly, &start).end_state,
        &start
    ));

    // Length is counted in UTF-16 code units: 10,000 astral characters are 20,000 units.
    let astral = format!("/*{}", "\u{1F600}".repeat(9_999));
    assert_eq!(astral.encode_utf16().count(), 20_000);
    assert!(Arc::ptr_eq(
        &tokenizer.tokenize(&astral, &start).end_state,
        &start
    ));
    let astral_short = format!("/*{}", "\u{1F600}".repeat(9_998));
    assert_ne!(*tokenizer.tokenize(&astral_short, &start).end_state, *start);
}

fn registry_with(scope: &str, grammar: &str) -> Registry {
    let mut src = MemorySource::default();
    src.grammars
        .insert(scope.into(), grammar.as_bytes().to_vec());
    Registry::new(vec![Arc::new(src)])
}

fn scopes_of(grammar: &nuce_syntax::Grammar, line: &str) -> Vec<(String, String)> {
    let r = grammar.tokenize_line(line, &grammar.initial_state(), None);
    r.tokens
        .iter()
        .map(|t| {
            let scopes: Vec<&str> = t.scopes.iter().map(|s| &**s).collect();
            (line[t.start..t.end].to_string(), scopes.join(" "))
        })
        .collect()
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn non_ascii_scope_names_from_captures_do_not_panic() {
    // `$1` substitution puts text from the document into a scope name.
    let registry = registry_with(
        "source.u",
        r#"{"scopeName":"source.u","patterns":[{"match":"(\\w+)","name":"entity.$1"}]}"#,
    );
    let grammar = registry.grammar_for_scope("source.u").unwrap();
    let tokens = scopes_of(&grammar, "abc é");
    assert!(
        tokens.contains(&("abc".into(), "source.u entity.abc".into())),
        "{tokens:?}"
    );
    assert!(
        tokens.contains(&("é".into(), "source.u entity.é".into())),
        "{tokens:?}"
    );
    // The binary path computes token types from the same names.
    let r = grammar.tokenize_line2("abc é", &grammar.initial_state(), None);
    assert!(!r.tokens.is_empty());

    // The same through a vendored grammar: a tag name with a non-ASCII letter.
    let html = Registry::builtin()
        .grammar_for_scope("text.html.basic")
        .unwrap();
    let r = html.tokenize_line("<café>x</café>", &html.initial_state(), None);
    assert!(!r.tokens.is_empty());
    let r2 = html.tokenize_line2("<café>x</café>", &html.initial_state(), None);
    assert!(!r2.tokens.is_empty());
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn empty_include_does_not_recurse() {
    let registry = registry_with(
        "source.e",
        r#"{"scopeName":"source.e","patterns":[{"include":""},{"match":"x","name":"x"}]}"#,
    );
    let grammar = registry.grammar_for_scope("source.e").unwrap();
    assert_eq!(
        scopes_of(&grammar, "x"),
        vec![("x".to_string(), "source.e x".to_string())]
    );
    // Also as the only pattern.
    let registry = registry_with(
        "source.e",
        r#"{"scopeName":"source.e","patterns":[{"include":""}]}"#,
    );
    let grammar = registry.grammar_for_scope("source.e").unwrap();
    assert_eq!(scopes_of(&grammar, "x").len(), 1);
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn cyclic_includes_contribute_nothing() {
    let registry = registry_with(
        "source.c",
        r##"{"scopeName":"source.c",
            "patterns":[{"include":"#a"},{"match":"x","name":"x"}],
            "repository":{
              "a":{"patterns":[{"include":"#b"}]},
              "b":{"patterns":[{"include":"#a"}]}}}"##,
    );
    let grammar = registry.grammar_for_scope("source.c").unwrap();
    assert_eq!(
        scopes_of(&grammar, "x"),
        vec![("x".to_string(), "source.c x".to_string())]
    );
}

/// The metadata of the token that contains byte `offset` of a `tokenize_line2` result.
fn metadata_at(tokens: &[u32], offset: usize) -> u32 {
    tokens
        .chunks(2)
        .take_while(|c| c[0] as usize <= offset)
        .last()
        .map(|c| c[1])
        .unwrap()
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn embedded_language_id_is_in_token_metadata() {
    use nuce_syntax::textmate::encoded::language_id;
    let registry = Registry::new(vec![Arc::new(nuce_syntax::BuiltinSource)]);
    let html = registry.grammar_for_language("html").unwrap();
    let html_id = registry.codec().encode("html");
    let css_id = registry.codec().encode("css");
    assert_ne!(html_id, css_id);
    let line = "<style>a{b:c}</style>";
    // `<style>` content is tokenized by the embedded CSS grammar on the same line.
    let tokens = html
        .tokenize_line2(line, &html.initial_state(), None)
        .tokens;
    assert_eq!(
        language_id(metadata_at(&tokens, 0)),
        html_id,
        "the tag is html"
    );
    assert_eq!(
        language_id(metadata_at(&tokens, line.find('{').unwrap())),
        css_id,
        "the rule body is css"
    );
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn token_types_override_is_in_token_metadata() {
    use nuce_syntax::textmate::encoded::{StandardTokenType, token_type};
    let registry = Registry::new(vec![Arc::new(nuce_syntax::BuiltinSource)]);
    let ts = registry.grammar_for_language("typescript").unwrap();
    let start = ts.initial_state();

    // Plain string contents are `String`...
    let plain = "const x = \"mod\";";
    let r = ts.tokenize_line2(plain, &start, None);
    let at = plain.find("mod").unwrap();
    assert_eq!(
        token_type(metadata_at(&r.tokens, at)),
        StandardTokenType::String
    );

    // ...but `source.ts` declares `"meta.import string.quoted": "other"`.
    let import = "import x from \"mod\";";
    let r = ts.tokenize_line2(import, &start, None);
    let at = import.find("mod").unwrap();
    assert_eq!(
        token_type(metadata_at(&r.tokens, at)),
        StandardTokenType::Other
    );
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn nested_capture_retokenization_has_its_own_search_identity() {
    // Inside capture 1 the string is "ca", so `a(?=b)` must not match there even though the
    // enclosing line "cabz" has it matching at 1; and after the capture the outer line's
    // cached searches must be in force again (`z`).
    let grammar = r##"{"scopeName":"source.n","patterns":[
        {"match":"(a)b","name":"outer","captures":{"1":{"patterns":[{"include":"#x"}]}}},
        {"include":"#x"}],
        "repository":{"x":{"match":"a(?=b)|z","name":"x"}}}"##;
    let mut src = MemorySource::default();
    src.grammars
        .insert("source.n".into(), grammar.as_bytes().to_vec());
    let registry = Registry::new(vec![Arc::new(src)]);
    let g = registry.grammar_for_scope("source.n").unwrap();
    let r = g.tokenize_line("cabz", &g.initial_state(), None);
    let toks: Vec<(&str, String)> = r
        .tokens
        .iter()
        .map(|t| {
            (
                &"cabz"[t.start..t.end],
                t.scopes.iter().map(|s| &**s).collect::<Vec<_>>().join(" "),
            )
        })
        .collect();
    assert!(
        toks.contains(&("a", "source.n outer".to_string())),
        "{toks:?}"
    );
    assert!(toks.contains(&("z", "source.n x".to_string())), "{toks:?}");
}
