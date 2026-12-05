//! The Oniguruma scanner (`OnigScanner.findNextMatchSync` of vscode-oniguruma) over the `onig`
//! crate: several regexes searched from a position, the earliest match winning and the lowest
//! index winning ties.
//!
//! vscode-oniguruma compiles with `ONIG_OPTION_CAPTURE_GROUP` and the default syntax
//! (`ONIG_SYNTAX_DEFAULT`), over UTF-8. Offsets here are UTF-8 byte offsets.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use onig::{Regex, RegexOptions, Region, Syntax};

use super::rule::RegExpSource;
use super::utils::Capture;

static COMPILE_ERRORS: AtomicUsize = AtomicUsize::new(0);
static COMPILE_ERROR_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// How many regexes failed to compile since process start. Regexes compile on first use, so
/// this only covers regexes that have been searched with. A failing regex is replaced by one
/// that never matches (vscode-textmate would throw). That every regex of every vendored grammar
/// compiles is asserted by the `every_builtin_regex_compiles` unit test, not by this counter.
#[must_use]
pub fn regex_compile_errors() -> usize {
    COMPILE_ERRORS.load(Ordering::Relaxed)
}

/// The first few compile error messages (pattern and Oniguruma's description).
#[must_use]
pub fn regex_compile_error_log() -> Vec<String> {
    COMPILE_ERROR_LOG
        .lock()
        .map(|l| l.clone())
        .unwrap_or_default()
}

/// Compile with the options vscode-oniguruma uses.
pub(crate) fn try_compile(pattern: &str) -> Result<Regex, onig::Error> {
    Regex::with_options(
        pattern,
        RegexOptions::REGEX_OPTION_CAPTURE_GROUP,
        Syntax::default(),
    )
}

pub(crate) fn compile(pattern: &str) -> Regex {
    #[cfg(feature = "counters")]
    crate::counters::record_regex_compile();
    match try_compile(pattern) {
        Ok(r) => r,
        Err(e) => {
            COMPILE_ERRORS.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut log) = COMPILE_ERROR_LOG.lock()
                && log.len() < 32
            {
                log.push(format!("{pattern:?}: {}", e.description()));
            }
            Regex::with_options(
                "(?!)",
                RegexOptions::REGEX_OPTION_CAPTURE_GROUP,
                Syntax::default(),
            )
            .expect("`(?!)` compiles")
        }
    }
}

/// A set of regexes with the rule id each one stands for. Each regex compiles on its first
/// search and is shared by every list and anchor variant that contains it.
pub(crate) struct CompiledRule {
    sources: Vec<Arc<RegExpSource>>,
    rules: Vec<i32>,
    allow_a: bool,
    allow_g: bool,
}

/// A match: the rule id of the regex that matched and its capture offsets.
pub(crate) struct FindResult {
    pub rule_id: i32,
    pub captures: Arc<[Capture]>,
}

impl CompiledRule {
    pub(crate) fn new(
        sources: Vec<Arc<RegExpSource>>,
        rules: Vec<i32>,
        allow_a: bool,
        allow_g: bool,
    ) -> Self {
        Self {
            sources,
            rules,
            allow_a,
            allow_g,
        }
    }

    #[cfg(test)]
    fn from_patterns(patterns: &[&str], rules: Vec<i32>) -> Self {
        let sources = patterns
            .iter()
            .map(|p| Arc::new(RegExpSource::new(p, 0)))
            .collect();
        Self::new(sources, rules, true, true)
    }

    /// `findNextMatchSync(text, start)`. `line_id` identifies `text` for the per-regex search
    /// caches.
    pub(crate) fn find_next_match(
        &self,
        text: &str,
        start: usize,
        line_id: u64,
    ) -> Option<FindResult> {
        let mut best: Option<(usize, usize, Arc<[Capture]>)> = None; // (start, index, captures)
        let mut region = Region::new();
        for (index, source) in self.sources.iter().enumerate() {
            let regex = source.regex(self.allow_a, self.allow_g);
            // A later regex can only win by starting strictly before the best so far. (The
            // search range cannot be narrowed to express that: Oniguruma's optimizations
            // treat it as a bound on the match end too.)
            let Some(captures) = regex.search(text, start, line_id, &mut region) else {
                continue;
            };
            let pos = captures[0].0;
            if best.as_ref().is_none_or(|(s, _, _)| pos < *s) {
                best = Some((pos, index, captures));
                if pos == start {
                    break;
                }
            }
        }
        let (_, index, captures) = best?;
        Some(FindResult {
            rule_id: self.rules[index],
            captures,
        })
    }
}

/// A fresh identity for a string about to be tokenized (see [`RegExpSource::regex`]'s cache).
pub(crate) fn new_line_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earliest_match_wins_and_ties_go_to_lowest_index() {
        let c = CompiledRule::from_patterns(&["b", "a", "ab"], vec![10, 20, 30]);
        let r = c.find_next_match("xxab", 0, new_line_id()).unwrap();
        assert_eq!((r.rule_id, r.captures[0]), (20, (2, 3)));
        let c = CompiledRule::from_patterns(&["ab", "a"], vec![1, 2]);
        let r = c.find_next_match("ab", 0, new_line_id()).unwrap();
        assert_eq!(r.rule_id, 1);
    }

    #[test]
    fn g_anchor_matches_at_the_search_start() {
        let c = CompiledRule::from_patterns(&["\\Gb"], vec![1]);
        assert!(c.find_next_match("abc", 1, new_line_id()).is_some());
        assert!(c.find_next_match("abc", 0, new_line_id()).is_none());
    }

    #[test]
    fn unmatched_groups_are_empty_at_zero() {
        let c = CompiledRule::from_patterns(&["(a)|(b)"], vec![1]);
        let r = c.find_next_match("xb", 0, new_line_id()).unwrap();
        assert_eq!(*r.captures, [(1, 2), (0, 0), (1, 2)]);
    }
}

#[cfg(test)]
mod compile_all {
    use super::*;
    use serde_json::Value;

    /// Collect every `match`/`begin`/`end`/`while` regex string, anywhere in a grammar
    /// (repository, patterns, captures, injections).
    fn collect(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, child) in m {
                    match (k.as_str(), child) {
                        ("match" | "begin" | "end" | "while", Value::String(s)) => {
                            out.push(s.clone());
                        }
                        _ => collect(child, out),
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|c| collect(c, out)),
            _ => {}
        }
    }

    // spec: syntax-highlighting/textmate-tokenization-semantics
    #[test]
    fn every_builtin_regex_compiles() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nuce-assets/data/grammars");
        let (mut count, mut failures) = (0usize, Vec::new());
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let mut sources = Vec::new();
            collect(&value, &mut sources);
            for src in sources {
                count += 1;
                let rs = RegExpSource::new(&src, 0);
                // Back-references in `end`/`while` are resolved from the begin match at run
                // time; here they resolve to empty text.
                let rs = if rs.has_back_references {
                    let resolved = rs.resolve_back_references("", &[]);
                    rs.with_source(&resolved)
                } else {
                    rs
                };
                // Every anchor variant the scanner can ask for.
                for (a, g) in [(false, false), (false, true), (true, false), (true, true)] {
                    let text = rs.resolve_anchors(a, g);
                    if let Err(e) = try_compile(text) {
                        failures.push(format!(
                            "{}: {text:?}: {}",
                            path.file_name().unwrap().to_string_lossy(),
                            e.description()
                        ));
                    }
                }
            }
        }
        eprintln!("compiled {count} regex sources");
        assert!(count > 10_000, "found only {count} regexes");
        assert!(
            failures.is_empty(),
            "{} failures: {:?}",
            failures.len(),
            &failures[..failures.len().min(10)]
        );
    }
}
