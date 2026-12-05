//! Language identification: file name, pattern, extension and first line, last registered first.

mod common;

use std::cell::Cell;
use std::sync::Arc;

use common::MemorySource;
use nuce_syntax::AssetSource;
use nuce_syntax::languages::{self, LanguageRegistry, grammar_scope};

fn id(path: &str) -> String {
    languages::identify(path, || None).to_string()
}

fn custom(languages_json: &str) -> LanguageRegistry {
    let source = MemorySource {
        languages: Some(languages_json.as_bytes().to_vec()),
        ..MemorySource::default()
    };
    LanguageRegistry::new(&[Arc::new(source) as Arc<dyn AssetSource>])
}

// spec: syntax-highlighting/language-identification
#[test]
fn extension_match() {
    assert_eq!(id("src/main.rs"), "rust");
    assert_eq!(id("index.d.ts"), "typescript");
    assert_eq!(id("DATA.JSON"), "json");
}

// spec: syntax-highlighting/language-identification
#[test]
fn file_name_beats_extension() {
    assert_eq!(id("tsconfig.json"), "jsonc");
    assert_eq!(id("settings.json"), "jsonc");
}

// spec: syntax-highlighting/language-identification
#[test]
fn pattern_beats_extension() {
    assert_eq!(id("tsconfig.base.json"), "jsonc");
    assert_eq!(id("Dockerfile.dev"), "dockerfile");
}

// spec: syntax-highlighting/language-identification
#[test]
fn exact_file_names() {
    assert_eq!(id("Makefile"), "makefile");
    assert_eq!(id("GNUmakefile"), "makefile");
}

// spec: syntax-highlighting/language-identification
#[test]
fn first_line_decides_when_the_path_does_not() {
    let lang = languages::identify("run", || Some("#!/usr/bin/env python3".to_string()));
    assert_eq!(lang, "python");
}

// spec: syntax-highlighting/language-identification
#[test]
fn unknown_falls_back_to_plaintext() {
    let lang = languages::identify("NOTES", || Some("hello".to_string()));
    assert_eq!(lang, "plaintext");
    assert_eq!(languages::identify("NOTES", || None), "plaintext");
    assert_eq!(id("notes.txt"), "plaintext");
}

// spec: syntax-highlighting/language-identification
#[test]
fn first_line_is_read_only_when_the_path_matches_nothing() {
    let calls = Cell::new(0);
    let lang = languages::identify("main.rs", || {
        calls.set(calls.get() + 1);
        Some("#!/usr/bin/env python3".to_string())
    });
    assert_eq!(lang, "rust");
    assert_eq!(calls.get(), 0);
    let _ = languages::identify("run", || {
        calls.set(calls.get() + 1);
        None
    });
    assert_eq!(calls.get(), 1);
}

// spec: syntax-highlighting/language-identification
#[test]
fn first_line_ignores_a_byte_order_mark() {
    let lang = languages::identify("run", || Some("\u{feff}#!/bin/bash".to_string()));
    assert_eq!(lang, "shellscript");
}

// spec: syntax-highlighting/language-identification
#[test]
fn last_registered_wins_and_longest_extension_wins() {
    let reg = custom(
        r##"{"languages":[
            {"id":"first","extensions":[".x",".tar.x"],"filenames":["Same"],"filenamePatterns":["*.pat"]},
            {"id":"second","extensions":[".x"],"filenames":["same"],"filenamePatterns":["*.pat"]},
            {"id":"third","extensions":[".y"],"firstLine":"^#!one"},
            {"id":"fourth","firstLine":"#!one"}
        ]}"##,
    );
    let at = |p: &str| reg.identify(p, || None).to_string();
    // Same extension, same length: the later registration wins.
    assert_eq!(at("a.x"), "second");
    // A longer extension beats a later registration of a shorter one.
    assert_eq!(at("a.tar.x"), "first");
    // File names compare case-insensitively; the later registration wins.
    assert_eq!(at("SAME"), "second");
    assert_eq!(at("dir/same"), "second");
    assert_eq!(at("q.pat"), "second");
    // The first line is searched last-registered first; `^` is added when missing.
    let line = |l: &str| reg.identify("noext", || Some(l.to_string())).to_string();
    assert_eq!(line("#!one"), "fourth");
    assert_eq!(line("x #!one"), "plaintext");
}

// spec: syntax-highlighting/language-identification
#[test]
fn pattern_on_path_and_longest_pattern() {
    let reg = custom(
        r#"{"languages":[
            {"id":"short","filenamePatterns":["*.json"]},
            {"id":"long","filenamePatterns":["*.config.json"]},
            {"id":"hooks","filenamePatterns":["**/.github/hooks/*.json"]}
        ]}"#,
    );
    let at = |p: &str| reg.identify(p, || None).to_string();
    assert_eq!(at("a.json"), "short");
    assert_eq!(at("a.config.json"), "long");
    // A pattern with `/` matches the full path.
    assert_eq!(at("/w/.github/hooks/pre.json"), "hooks");
    assert_eq!(at("/w/other/pre.json"), "short");
}

// spec: syntax-highlighting/language-identification
#[test]
fn invalid_or_empty_matching_first_line_regexes_are_ignored() {
    // `(a)?` matches the empty string, which VS Code does not register.
    let reg = custom(
        r#"{"languages":[
            {"id":"bad","firstLine":"("},
            {"id":"empty","firstLine":"(a)?"},
            {"id":"fine","firstLine":"^fine"}
        ]}"#,
    );
    let line = |l: &str| reg.identify("noext", || Some(l.to_string())).to_string();
    assert_eq!(line("fine and dandy"), "fine");
    assert_eq!(line("zzz"), "plaintext");
}

#[test]
fn grammar_scope_follows_the_contributed_grammar() {
    let rust = languages::identify("a.rs", || None);
    assert_eq!(grammar_scope(&rust).as_deref(), Some("source.rust"));
    assert_eq!(grammar_scope(&languages::LanguageId::plaintext()), None);
}

#[test]
fn every_builtin_first_line_regex_compiles() {
    // Each shebang the contributions mention identifies its language.
    let cases = [
        ("#!/usr/bin/env node", "javascript"),
        ("#!/usr/bin/ruby", "ruby"),
        ("#!/usr/bin/env perl", "perl"),
        ("#cloud-config", "yaml"),
        ("<?xml version=\"1.0\"?>", "xml"),
        ("#!/usr/bin/env deno", "typescript"),
        ("#!/usr/bin/env groovy", "groovy"),
    ];
    for (line, want) in cases {
        let got = languages::identify("script", || Some(line.to_string()));
        assert_eq!(got, want, "first line {line:?}");
    }
}

// spec: syntax-highlighting/language-identification
#[test]
fn empty_extensions_and_filenames_are_not_registered() {
    let reg = custom(r#"{"languages":[{"id":"odd","extensions":[""],"filenames":[""]}]}"#);
    assert_eq!(reg.identify("anything", || None), "plaintext");
    assert_eq!(reg.identify("noext", || None), "plaintext");
}

// spec: syntax-highlighting/language-identification
#[test]
fn only_the_first_1000_characters_of_the_first_line_are_tested() {
    let long = format!("{}<svg", "a".repeat(2000));
    let short = format!("{}<svg", "a".repeat(10));
    assert_eq!(
        languages::identify("data", || Some(long.clone())).to_string(),
        "plaintext"
    );
    assert_eq!(
        languages::identify("data", || Some(short.clone())).to_string(),
        "xml"
    );
    // The BOM is stripped before the 1000-character cut: 996 `a`s then `<svg` fit exactly, so
    // this is xml (cutting first would count the BOM and drop the final `g`).
    let bom = format!("\u{feff}{}<svg", "a".repeat(996));
    assert_eq!(languages::identify("data", || Some(bom)).to_string(), "xml");
    // Multi-byte characters are counted as characters, cut on a boundary.
    let wide = format!("{}<svg", "é".repeat(2000));
    assert_eq!(
        languages::identify("data", || Some(wide)).to_string(),
        "plaintext"
    );
}
