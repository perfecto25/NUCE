//! The vscode-textmate first-mate and suite1 test cases, run against the engine.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{MemorySource, grammar_json};
use nuce_syntax::{Registry, StateStack};
use serde_json::{Value, json};

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/first-mate")
}

/// Runs every case of one tests file; returns `(passed, failures)`.
fn run_suite(file: &Path) -> (usize, Vec<String>) {
    let tests: Vec<Value> = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let dir = file.parent().unwrap();
    let (mut passed, mut failures) = (0, Vec::new());
    for t in &tests {
        let desc = t["desc"].as_str().unwrap_or("").to_string();
        match run_case(dir, t) {
            Ok(()) => passed += 1,
            Err(e) => failures.push(format!("{desc}: {e}")),
        }
    }
    (passed, failures)
}

fn run_case(dir: &Path, t: &Value) -> Result<(), String> {
    let mut src = MemorySource::default();
    let mut scope_name = t["grammarScopeName"].as_str().map(str::to_string);
    for g in t["grammars"].as_array().unwrap() {
        let path = g.as_str().unwrap();
        let content = std::fs::read_to_string(dir.join(path)).unwrap();
        let bytes = grammar_json(&content);
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        let scope = v["scopeName"]
            .as_str()
            .unwrap_or_else(|| panic!("no scopeName in {path}"))
            .to_string();
        if scope_name.is_none() && Some(path) == t["grammarPath"].as_str() {
            scope_name = Some(scope.clone());
        }
        src.grammars.insert(scope, bytes);
    }
    let scope_name = scope_name.ok_or("no grammar for test")?;
    if let Some(inj) = t["grammarInjections"].as_array() {
        let grammars: Vec<Value> = inj
            .iter()
            .map(|s| json!({"scopeName": s, "path": "", "injectTo": [scope_name]}))
            .collect();
        src.languages =
            Some(serde_json::to_vec(&json!({"languages": [], "grammars": grammars})).unwrap());
    }
    let registry = Registry::new(vec![Arc::new(src)]);
    let grammar = registry
        .grammar_for_scope(&scope_name)
        .ok_or("grammar not found")?;
    let mut state: Arc<StateStack> = grammar.initial_state();
    for line in t["lines"].as_array().unwrap() {
        let text = line["line"].as_str().unwrap();
        let result = grammar.tokenize_line(text, &state, None);
        let actual: Vec<(String, Vec<String>)> = result
            .tokens
            .iter()
            .map(|tk| {
                (
                    text[tk.start..tk.end].to_string(),
                    tk.scopes.iter().map(ToString::to_string).collect(),
                )
            })
            .collect();
        let mut expected: Vec<(String, Vec<String>)> = line["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tk| {
                (
                    tk["value"].as_str().unwrap().to_string(),
                    tk["scopes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|s| s.as_str().unwrap().to_string())
                        .collect(),
                )
            })
            .collect();
        if !text.is_empty() {
            expected.retain(|(v, _)| !v.is_empty());
        }
        if actual != expected {
            return Err(format!(
                "line {text:?}\n  actual:   {actual:?}\n  expected: {expected:?}"
            ));
        }
        state = result.rule_stack;
    }
    Ok(())
}

fn run_named(files: &[&str]) {
    let (mut total, mut failures) = (0, Vec::new());
    for f in files {
        let (p, fails) = run_suite(&data_dir().join(f));
        total += p + fails.len();
        failures.extend(fails);
    }
    assert!(
        failures.is_empty(),
        "{} of {total} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
    eprintln!("first-mate: {total} cases passed");
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn first_mate_suite() {
    run_named(&["first-mate/tests.json"]);
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn suite1() {
    run_named(&["suite1/tests.json"]);
}

// spec: syntax-highlighting/textmate-tokenization-semantics
#[test]
fn suite1_while_tests() {
    run_named(&["suite1/whileTests.json"]);
}
