//! Grammars are parsed lazily and at most once. These tests read the grammar parse counter
//! and need the `counters` feature.
#![cfg(feature = "counters")]

use nuce_syntax::Registry;
use serde_json::Value;

fn tokenize_all(registry: &Registry, scope: &str, text: &str) -> Vec<String> {
    let grammar = registry.grammar_for_scope(scope).unwrap();
    let mut state = grammar.initial_state();
    let mut scopes = Vec::new();
    for line in text.lines() {
        let r = grammar.tokenize_line(line, &state, None);
        for t in &r.tokens {
            scopes.push(
                t.scopes
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        state = r.rule_stack;
    }
    scopes
}

/// Scope names `grammar` includes as external grammars (`scope` or `scope#rule`).
fn external_includes(bytes: &[u8]) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(inc)) = m.get("include")
                    && !inc.starts_with('#')
                    && !inc.starts_with('$')
                {
                    out.push(inc.split('#').next().unwrap().to_string());
                }
                m.values().for_each(|c| walk(c, out));
            }
            Value::Array(a) => a.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&serde_json::from_slice(bytes).unwrap(), &mut out);
    out
}

// spec: syntax-highlighting/lazy-grammar-loading
#[test]
fn only_the_needed_grammar_is_parsed() {
    let registry = Registry::new(vec![std::sync::Arc::new(nuce_syntax::BuiltinSource)]);
    assert!(
        registry.parsed_grammars().is_empty(),
        "nothing is parsed up front"
    );
    let rust = "// comment\nfn main() {\n    let s = \"x\";\n    println!(\"{}\", s);\n}\n";
    tokenize_all(&registry, "source.rust", rust);

    let parsed = registry.parsed_grammars();
    assert!(parsed.contains(&"source.rust".to_string()));
    // Allowed: source.rust itself, what it includes, and grammars injected into it.
    let mut allowed = vec!["source.rust".to_string()];
    allowed.extend(external_includes(
        nuce_assets::grammar("source.rust").unwrap(),
    ));
    let langs: Value = serde_json::from_slice(nuce_assets::languages_json()).unwrap();
    for g in langs["grammars"].as_array().unwrap() {
        let injects = g["injectTo"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s == "source.rust"));
        if injects {
            allowed.push(g["scopeName"].as_str().unwrap().to_string());
        }
    }
    for p in &parsed {
        assert!(
            allowed.contains(p),
            "{p} was parsed but source.rust neither includes nor receives it: {parsed:?}"
        );
    }
}

// spec: syntax-highlighting/lazy-grammar-loading
#[test]
fn embedded_grammar_loads_on_demand() {
    let registry = Registry::new(vec![std::sync::Arc::new(nuce_syntax::BuiltinSource)]);
    let md = "# Title\n\n```ts\nconst x: number = 1;\n```\n";
    let scopes = tokenize_all(&registry, "text.html.markdown", md);
    assert!(
        registry
            .parsed_grammars()
            .contains(&"source.ts".to_string())
    );
    assert!(
        scopes
            .iter()
            .any(|s| s.contains("meta.embedded.block.typescript") && s.contains("storage.type.ts")),
        "code block tokens carry source.ts scopes: {scopes:?}"
    );
}

// spec: syntax-highlighting/lazy-grammar-loading
#[test]
fn grammars_are_parsed_once() {
    let registry = Registry::new(vec![std::sync::Arc::new(nuce_syntax::BuiltinSource)]);
    tokenize_all(&registry, "source.ts", "const a = 1;\n");
    tokenize_all(&registry, "source.ts", "let b = 2;\n");
    // An embedding grammar reuses the parsed file as well.
    tokenize_all(&registry, "text.html.markdown", "```ts\nlet c;\n```\n");
    let count = registry
        .parsed_grammars()
        .iter()
        .filter(|s| *s == "source.ts")
        .count();
    assert_eq!(count, 1);
    // The global counter moved too.
    assert!(nuce_syntax::counters::grammar_parses() >= 1);
}
