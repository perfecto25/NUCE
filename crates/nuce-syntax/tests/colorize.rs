//! VS Code's colorize fixtures, with the language chosen by `languages::identify`: token text
//! and scopes must equal the `colorize-results` files, and every token's foreground color in
//! each of the ten built-in themes must equal the color in that theme's `r` entry.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nuce_syntax::theme::builtin_themes;
use nuce_syntax::{AssetSource, BuiltinSource, ColorTheme, Grammar, Registry, languages};
use serde_json::Value;

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/colorize")
}

/// VS Code splits model lines on `\r\n`, `\r` and `\n`.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                lines.push(&text[start..i]);
                start = i + 1;
            }
            b'\r' => {
                lines.push(&text[start..i]);
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    lines.push(&text[start..]);
    lines
}

/// The fixture's text, as VS Code's models see it.
fn read_fixture(fixture: &str) -> String {
    let bytes = std::fs::read(data_dir().join("fixtures").join(fixture)).unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The expected tokens of a fixture's `colorize-results` file.
fn read_expected(fixture: &str) -> Vec<Value> {
    let name = fixture.replacen('.', "_", 1) + ".json";
    serde_json::from_slice(&std::fs::read(data_dir().join("results").join(name)).unwrap()).unwrap()
}

/// The language `identify` gives a fixture (its file name, and its first line if needed).
fn language_of(fixture: &str, text: &str) -> languages::LanguageId {
    languages::identify(fixture, || {
        split_lines(text).first().map(|l| (*l).to_string())
    })
}

fn grammar_for(registry: &Registry, fixture: &str, text: &str) -> Result<Arc<Grammar>, String> {
    let language = language_of(fixture, text);
    registry
        .grammar_for_language(language.as_str())
        .ok_or_else(|| format!("{fixture}: no grammar for language {language}"))
}

/// One merged token of a fixture: its text and scopes, and (when a theme is set) the metadata
/// the engine encoded for it.
struct Merged {
    text: String,
    scopes: String,
    metadata: u32,
}

/// Tokenizes a fixture line by line with scope names (and, with `with_metadata`, the encoded
/// metadata at the start of every token), merging adjacent tokens with equal scope lists.
fn tokenize_fixture(grammar: &Grammar, text: &str, with_metadata: bool) -> Vec<Merged> {
    let mut actual: Vec<Merged> = Vec::new();
    let mut state = grammar.initial_state();
    for line in split_lines(text) {
        let r = grammar.tokenize_line(line, &state, None);
        // The binary tokens (start, metadata) of the same line. They merge adjacent tokens
        // with equal metadata, so each scope token lies inside exactly one of them.
        let binary = with_metadata.then(|| grammar.tokenize_line2(line, &state, None).tokens);
        // Scope tokens arrive in order, so one cursor over the binary tokens serves them all.
        let mut cursor = 0;
        let mut metadata_at = |pos: usize| -> u32 {
            let b = binary.as_ref().unwrap();
            while (cursor + 1) * 2 < b.len() && b[(cursor + 1) * 2] as usize <= pos {
                cursor += 1;
            }
            b[cursor * 2 + 1]
        };
        let mut prev_scopes: Option<&Vec<Arc<str>>> = None;
        for t in &r.tokens {
            if t.start == t.end {
                continue;
            }
            if prev_scopes == Some(&t.scopes) {
                actual
                    .last_mut()
                    .unwrap()
                    .text
                    .push_str(&line[t.start..t.end]);
                continue;
            }
            prev_scopes = Some(&t.scopes);
            let scopes: Vec<&str> = t.scopes.iter().map(|s| &**s).collect();
            actual.push(Merged {
                text: line[t.start..t.end].to_string(),
                scopes: scopes.join(" "),
                metadata: if with_metadata {
                    metadata_at(t.start)
                } else {
                    0
                },
            });
        }
        state = r.rule_stack;
    }
    actual
}

/// Tokenizes a fixture and compares with its results; returns the token count or the first
/// difference.
fn check_fixture(registry: &Registry, fixture: &str) -> Result<usize, String> {
    let text = read_fixture(fixture);
    let expected = read_expected(fixture);
    let grammar = grammar_for(registry, fixture, &text)?;
    let actual = tokenize_fixture(&grammar, &text, false);

    for (i, e) in expected.iter().enumerate() {
        let want = (e["c"].as_str().unwrap(), e["t"].as_str().unwrap());
        match actual.get(i) {
            Some(got) if (got.text.as_str(), got.scopes.as_str()) == want => {}
            got => {
                return Err(format!(
                    "{fixture}: token {i}\n  actual:   {:?}\n  expected: {want:?}",
                    got.map(|g| (&g.text, &g.scopes))
                ));
            }
        }
    }
    if actual.len() != expected.len() {
        return Err(format!(
            "{fixture}: {} tokens, expected {}",
            actual.len(),
            expected.len()
        ));
    }
    Ok(actual.len())
}

fn fixture_names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(data_dir().join("fixtures"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Checks every token's foreground in one theme against the `r` entry named `stem`; returns
/// the number of tokens that matched and the mismatches.
fn check_fixture_colors(
    registry: &Registry,
    theme: &ColorTheme,
    stem: &str,
    fixture: &str,
) -> (usize, Vec<String>) {
    let text = read_fixture(fixture);
    let expected = read_expected(fixture);
    let grammar = grammar_for(registry, fixture, &text).unwrap();
    let actual = tokenize_fixture(&grammar, &text, true);
    assert_eq!(actual.len(), expected.len(), "{fixture}: token count");
    let (mut ok, mut bad) = (0, Vec::new());
    for (a, e) in actual.iter().zip(&expected) {
        let r = e["r"][stem]
            .as_str()
            .unwrap_or_else(|| panic!("{fixture}: no {stem}"));
        let want = r
            .rsplit_once('#')
            .map(|(_, h)| format!("#{}", h.to_uppercase()))
            .unwrap();
        let got = theme.token_style(a.metadata).0.to_hex();
        if got == want {
            ok += 1;
        } else {
            bad.push(format!(
                "{fixture} [{stem}] token {:?} ({}): expected {r:?}, actual {got}",
                a.text, a.scopes
            ));
        }
    }
    (ok, bad)
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn colorize_fixtures_scopes() {
    let registry = Registry::builtin();
    let names = fixture_names();
    let (mut tokens, mut failures) = (0, Vec::new());
    for n in &names {
        match check_fixture(registry, n) {
            Ok(c) => tokens += c,
            Err(e) => failures.push(e),
        }
    }
    eprintln!(
        "colorize: {} of {} fixtures passed, {tokens} tokens",
        names.len() - failures.len(),
        names.len()
    );
    assert!(
        nuce_syntax::textmate::regex_compile_errors() == 0,
        "regex compile errors: {:?}",
        nuce_syntax::textmate::regex_compile_error_log()
    );
    assert!(
        failures.is_empty(),
        "{} fixtures failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn every_builtin_grammar_parses() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nuce-assets/data/grammars");
    let mut bad = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let bytes = std::fs::read(&p).unwrap();
        if let Err(err) = serde_json::from_slice::<nuce_syntax::textmate::RawGrammar>(&bytes) {
            bad.push(format!("{}: {err}", p.display()));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn colorize_fixtures_colors_in_every_builtin_theme() {
    let themes = builtin_themes();
    assert_eq!(themes.len(), 10, "ten built-in themes");
    let names = fixture_names();
    // One registry per theme (grammars cache their theme's attributes), one thread per theme.
    let results: Vec<(String, usize, Vec<String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = themes
            .iter()
            .map(|info| {
                let names = &names;
                scope.spawn(move || {
                    let theme = ColorTheme::load(&info.id).unwrap();
                    let registry =
                        Registry::new(vec![Arc::new(BuiltinSource) as Arc<dyn AssetSource>]);
                    registry.set_theme(theme.provider());
                    let stem = info.path.trim_end_matches(".json").to_string();
                    let (mut ok, mut bad) = (0, Vec::new());
                    for n in names {
                        let (o, b) = check_fixture_colors(&registry, &theme, &stem, n);
                        ok += o;
                        bad.extend(b);
                    }
                    (info.id.clone(), ok, bad)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut failures = Vec::new();
    for (id, ok, bad) in &results {
        eprintln!(
            "colorize colors: {id}: {ok} of {} tokens match",
            ok + bad.len()
        );
        failures.extend(bad.iter().take(20).cloned());
    }
    assert!(
        results.iter().all(|(_, _, bad)| bad.is_empty()),
        "color mismatches (first 20 per theme):\n{}",
        failures.join("\n")
    );
}
