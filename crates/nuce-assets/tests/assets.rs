//! Conformance tests for the vendored data (spec: assets).

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("valid strict JSON")
}

fn grammar_contributions() -> Vec<Value> {
    json(nuce_assets::languages_json())["grammars"]
        .as_array()
        .expect("grammars array")
        .clone()
}

fn language_contributions() -> Vec<Value> {
    json(nuce_assets::languages_json())["languages"]
        .as_array()
        .expect("languages array")
        .clone()
}

// spec: assets/vendored-vs-code-language-and-theme-data
#[test]
fn source_is_recorded() {
    let source = std::str::from_utf8(nuce_assets::source()).unwrap();
    let get = |key: &str| {
        source
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .map_or_else(|| panic!("SOURCE has no {key}"), str::trim)
    };
    assert_eq!(get("vscode_tag:"), "1.149.0");
    let commit = get("vscode_commit:");
    assert_eq!(commit.len(), 40);
    assert!(commit.bytes().all(|b| b.is_ascii_hexdigit()));
    // The file on disk is what is embedded.
    let on_disk = fs::read(crate_dir().join("data/SOURCE")).unwrap();
    assert_eq!(on_disk, nuce_assets::source());
}

// spec: assets/vendored-vs-code-language-and-theme-data
#[test]
fn every_grammar_contribution_resolves() {
    // The same grammar can be registered for several languages (ini/properties, the four prompt
    // languages, yaml/dockercompose), so a scope name may repeat across contributions, but
    // always with the same grammar path.
    let mut path_by_scope: BTreeMap<String, String> = BTreeMap::new();
    let contributions = grammar_contributions();
    assert!(contributions.len() > 80);
    for g in &contributions {
        let scope = g["scopeName"].as_str().expect("scopeName");
        let path = g["path"].as_str().expect("path");
        let seen = path_by_scope
            .entry(scope.to_string())
            .or_insert_with(|| path.to_string());
        assert_eq!(
            seen, path,
            "scope {scope} registered with two different files"
        );
    }
    for scope in path_by_scope.keys() {
        let bytes = nuce_assets::grammar(scope).unwrap_or_else(|| panic!("no grammar for {scope}"));
        let grammar = json(bytes);
        assert_eq!(grammar["scopeName"].as_str(), Some(scope.as_str()));
    }
    // Every embedded grammar file is also a contribution.
    let files = grammar_files();
    assert_eq!(files.len(), path_by_scope.len());
}

// spec: assets/vendored-vs-code-language-and-theme-data
#[test]
fn every_language_configuration_resolves() {
    let mut checked = 0;
    for l in language_contributions() {
        if l.get("configuration").is_none() {
            continue;
        }
        let id = l["id"].as_str().expect("language id");
        let bytes = nuce_assets::language_configuration(id)
            .unwrap_or_else(|| panic!("no configuration for {id}"));
        assert!(
            json(bytes).is_object(),
            "{id} configuration is a JSON object"
        );
        checked += 1;
    }
    assert!(checked > 50);
    assert!(nuce_assets::language_configuration("no-such-language").is_none());
}

// spec: assets/vendored-vs-code-language-and-theme-data
#[test]
fn themes_are_vendored_with_their_include_chain() {
    let themes = json(nuce_assets::themes_json());
    let themes = themes.as_array().expect("theme list");
    let dark = themes
        .iter()
        .find(|t| t["id"] == "Dark 2026")
        .expect("Dark 2026 is listed");
    let file = dark["path"].as_str().unwrap();
    assert_eq!(file, "2026-dark.json");
    for t in themes {
        let file = t["path"].as_str().unwrap();
        let theme = json(nuce_assets::theme(file).unwrap_or_else(|| panic!("no theme {file}")));
        if let Some(inc) = theme["include"].as_str() {
            let inc = inc.trim_start_matches("./");
            assert!(
                nuce_assets::theme(inc).is_some(),
                "{file} includes missing {inc}"
            );
        }
    }
}

// spec: assets/vendored-vs-code-language-and-theme-data
#[test]
fn generated_index_is_consistent() {
    // Mirrors `import.mjs --check` (which CI runs): generated.rs lists exactly the data files.
    let rs = fs::read_to_string(crate_dir().join("src/generated.rs")).unwrap();
    let listed: BTreeSet<String> = rs
        .split("include_bytes!(\"../")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().to_string())
        .collect();
    let mut on_disk: BTreeSet<String> = BTreeSet::new();
    for dir in ["grammars", "language-configuration", "themes"] {
        for f in list_files(&crate_dir().join("data").join(dir)) {
            on_disk.insert(format!("data/{dir}/{f}"));
        }
    }
    for f in ["languages.json", "themes.json", "SOURCE", "licenses.json"] {
        on_disk.insert(format!("data/{f}"));
    }
    assert_eq!(listed, on_disk);
}

// spec: assets/embedded-assets-with-lazy-access
#[test]
fn lookup_returns_static_bytes_without_parsing() {
    let bytes: &'static [u8] = nuce_assets::grammar("source.rust").expect("source.rust");
    let on_disk = fs::read(crate_dir().join("data/grammars/source.rust.json")).unwrap();
    assert_eq!(bytes, on_disk.as_slice());
    // The same call returns the same static slice, not a copy.
    let again = nuce_assets::grammar("source.rust").unwrap();
    assert!(std::ptr::eq(bytes, again));
    assert!(nuce_assets::grammar("source.does-not-exist").is_none());
    assert!(nuce_assets::theme("nope.json").is_none());
}

// spec: assets/third-party-attribution-for-vendored-data
#[test]
fn every_grammar_is_attributed() {
    let licenses = json(nuce_assets::licenses_json());
    let licenses = licenses.as_array().expect("licenses array");
    let mut per_file: BTreeMap<&str, usize> = BTreeMap::new();
    for l in licenses {
        let file = l["file"].as_str().expect("file");
        *per_file.entry(file).or_default() += 1;
        for key in ["license", "source"] {
            assert!(
                l[key].as_str().is_some_and(|s| !s.is_empty()),
                "{file} has an empty {key}"
            );
        }
    }
    let files = grammar_files();
    for f in &files {
        assert_eq!(
            per_file.get(f.as_str()),
            Some(&1),
            "{f} needs exactly one license entry"
        );
    }
    assert_eq!(
        per_file.len(),
        files.len(),
        "licenses.json lists files that are not vendored"
    );
}

// spec: assets/third-party-attribution-for-vendored-data
#[test]
fn notice_covers_every_license() {
    let notice = fs::read_to_string(crate_dir().join("../../NOTICE")).unwrap();
    let begin = notice
        .find("BEGIN GENERATED SECTION: vscode-data")
        .expect("NOTICE has the vscode-data section");
    let end = notice
        .find("END GENERATED SECTION: vscode-data")
        .expect("NOTICE ends the vscode-data section");
    let section = &notice[begin..end];
    let licenses = json(nuce_assets::licenses_json());
    let names: BTreeSet<&str> = licenses
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["license"].as_str().unwrap())
        .collect();
    assert!(names.len() >= 3);
    for name in &names {
        assert!(
            section.contains(&format!("License: {name}")),
            "NOTICE lacks license {name}"
        );
    }
    // And every grammar is listed under its license.
    for l in licenses.as_array().unwrap() {
        let scope = l["scopeName"].as_str().unwrap();
        assert!(
            section.contains(&format!("- {scope}: ")),
            "NOTICE lacks grammar {scope}"
        );
    }
}

fn list_files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

fn grammar_files() -> Vec<String> {
    list_files(&crate_dir().join("data/grammars"))
}

// spec: assets/third-party-attribution-for-vendored-data
#[test]
fn license_texts_and_copyright_lines_are_present() {
    let licenses = json(nuce_assets::licenses_json());
    let notice = fs::read_to_string(crate_dir().join("../../NOTICE")).unwrap();
    let begin = notice.find("BEGIN GENERATED SECTION: vscode-data").unwrap();
    let end = notice.find("END GENERATED SECTION: vscode-data").unwrap();
    let section = &notice[begin..end];
    let mut files: BTreeSet<String> = BTreeSet::new();
    for l in licenses.as_array().unwrap() {
        let scope = l["scopeName"].as_str().unwrap();
        let upstreams = std::iter::once(l).chain(
            l.get("derived_from")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        );
        for u in upstreams {
            let c = u["copyright"].as_str().unwrap_or_default().trim();
            let lower = c.to_lowercase();
            let starts = lower.starts_with("copyright")
                || lower.starts_with("(c)")
                || c.starts_with('\u{a9}');
            let has_year_or_mark = c.bytes().any(|b| b.is_ascii_digit())
                || lower.contains("(c)")
                || c.contains('\u{a9}');
            let generic = c.starts_with("Copyright (c) ") && c.ends_with(" and contributors");
            assert!(
                starts && (has_year_or_mark || generic),
                "{scope} has a bad copyright line: {c:?}"
            );
            files.insert(
                u["license_file"]
                    .as_str()
                    .expect("license_file")
                    .to_string(),
            );
        }
        // The primary copyright line is in NOTICE.
        assert!(
            section.contains(l["copyright"].as_str().unwrap()),
            "NOTICE lacks the copyright of {scope}"
        );
    }
    for f in &files {
        let text = fs::read_to_string(crate_dir().join("data").join(f))
            .unwrap_or_else(|_| panic!("missing license text {f}"));
        assert!(
            text.trim().len() > 200,
            "{f} is too short to be a license text"
        );
        assert!(
            section.contains(&format!("crates/nuce-assets/data/{f}")),
            "NOTICE does not name {f}"
        );
    }
    // Apache-2.0 upstream NOTICE content is vendored and referenced too.
    for f in list_files(&crate_dir().join("data/licenses")) {
        assert!(
            section.contains(&format!("data/licenses/{f}")),
            "NOTICE does not name licenses/{f}"
        );
    }
}
