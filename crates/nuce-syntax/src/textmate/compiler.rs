// Ported from vscode-textmate `src/rule.ts` (`RuleFactory`) and the `initGrammar`,
// `getExternalGrammar` and `_collectInjections` parts of `src/grammar/grammar.ts` (MIT,
// Copyright (c) Microsoft Corporation), at commit faa1ee7b.

//! Compiles raw grammars into rules. In vscode-textmate raw rules are cloned and annotated with
//! their rule id; here raw grammars are shared and immutable, and a rule's identity is its
//! address.

use std::collections::HashMap;
use std::sync::Arc;

use super::matcher::{Selector, create_matchers};
use super::raw::{RawGrammar, RawRule};
use super::registry::RegistryShared;
use super::rule::{Captures, END_RULE_ID, RegExpSource, Rule, RuleKind, RuleTable, WHILE_RULE_ID};

/// A raw grammar prepared for use (`initGrammar`): its synthetic `$self` rule, and the grammar
/// whose `$self` is `$base` (`None` when it is its own base).
pub(crate) struct Inited {
    pub raw: Arc<RawGrammar>,
    pub self_rule: RawRule,
    /// `$self` of an injection grammar used as a rule (its `patterns`, no name).
    pub injection_rule: RawRule,
    pub base: Option<Arc<Inited>>,
}

impl Inited {
    pub(crate) fn new(raw: Arc<RawGrammar>, base: Option<Arc<Inited>>) -> Arc<Self> {
        let self_rule = RawRule {
            name: Some(raw.scope_name.clone()),
            patterns: raw.patterns.clone(),
            ..RawRule::default()
        };
        let injection_rule = RawRule {
            patterns: raw.patterns.clone(),
            ..RawRule::default()
        };
        Arc::new(Self {
            raw,
            self_rule,
            injection_rule,
            base,
        })
    }
}

/// The repository in scope while compiling a rule: the layers merged so far (later layers
/// override earlier ones), the grammar they belong to, and `$base`.
pub(crate) struct Repo<'a> {
    layers: Vec<(usize, &'a HashMap<String, RawRule>)>,
    owner: Arc<Inited>,
    base: Arc<Inited>,
}

impl<'a> Repo<'a> {
    fn of(owner: &'a Arc<Inited>) -> Self {
        Self {
            layers: vec![(oid(owner), &owner.raw.repository)],
            base: owner.base.clone().unwrap_or_else(|| owner.clone()),
            owner: owner.clone(),
        }
    }

    /// `mergeObjects({}, repository, extra)`.
    fn merged<'b>(&'b self, extra: &'b HashMap<String, RawRule>, extra_owner: usize) -> Repo<'b> {
        let mut layers = self.layers.clone();
        layers.push((extra_owner, extra));
        Repo {
            layers,
            owner: self.owner.clone(),
            base: self.base.clone(),
        }
    }

    /// A rule by name, with the grammar instance it belongs to.
    fn lookup(&self, name: &str) -> Option<(usize, &RawRule)> {
        self.layers
            .iter()
            .rev()
            .find_map(|(owner, l)| l.get(name).map(|r| (*owner, r)))
    }
}

/// How an `include` string refers to a rule (`parseInclude`).
enum IncludeReference<'a> {
    Base,
    Self_,
    Relative(&'a str),
    TopLevel(&'a str),
    TopLevelRepository(&'a str, &'a str),
}

fn parse_include(include: &str) -> IncludeReference<'_> {
    if include == "$base" {
        return IncludeReference::Base;
    }
    if include == "$self" {
        return IncludeReference::Self_;
    }
    match include.find('#') {
        None => IncludeReference::TopLevel(include),
        Some(0) => IncludeReference::Relative(&include[1..]),
        Some(i) => IncludeReference::TopLevelRepository(&include[..i], &include[i + 1..]),
    }
}

/// An injection: where it applies (`matcher`), with which priority, and the rule to run.
pub(crate) struct Injection {
    pub matcher: Selector,
    pub priority: i8,
    pub rule_id: u32,
}

/// One compilation run for a grammar: owns the rule table while building it.
pub(crate) struct Compiler<'r> {
    pub table: RuleTable,
    ids: HashMap<(usize, usize), u32>,
    included: HashMap<String, Arc<Inited>>,
    shared: &'r RegistryShared,
}

struct PatternsResult {
    patterns: Vec<u32>,
    has_missing_patterns: bool,
}

impl<'r> Compiler<'r> {
    pub(crate) fn new(shared: &'r RegistryShared) -> Self {
        Self {
            table: RuleTable::new(),
            ids: HashMap::new(),
            included: HashMap::new(),
            shared,
        }
    }

    /// Compile the root grammar and collect its injections. Returns the root rule id and the
    /// injections sorted by priority.
    pub(crate) fn compile_root(&mut self, root: &Arc<Inited>) -> (u32, Vec<Injection>) {
        let repo = Repo::of(root);
        let root_id = self.get_compiled_rule_id(&root.self_rule, oid(root), &repo);
        let injections = self.collect_injections(root);
        (root_id, injections)
    }

    /// `getExternalGrammar`.
    fn get_external_grammar(
        &mut self,
        scope: &str,
        base: Option<Arc<Inited>>,
    ) -> Option<Arc<Inited>> {
        if let Some(g) = self.included.get(scope) {
            return Some(g.clone());
        }
        let raw = self.shared.raw_grammar(scope)?;
        let inited = Inited::new(raw, base);
        self.included.insert(scope.to_string(), inited.clone());
        Some(inited)
    }

    /// `_collectInjections`.
    fn collect_injections(&mut self, root: &Arc<Inited>) -> Vec<Injection> {
        let mut result = Vec::new();
        if let Some(raw_injections) = &root.raw.injections {
            let repo = Repo::of(root);
            for (expression, rule) in &raw_injections.0 {
                self.collect_one(&mut result, expression, rule, oid(root), &repo);
            }
        }
        for name in self.shared.injection_scopes(&root.raw.scope_name) {
            let Some(inj) = self.get_external_grammar(&name, None) else {
                continue;
            };
            if let Some(selector) = inj.raw.injection_selector.as_deref()
                && !selector.is_empty()
            {
                let repo = Repo::of(&inj);
                self.collect_one(&mut result, selector, &inj.injection_rule, oid(&inj), &repo);
            }
        }
        result.sort_by_key(|i| i.priority);
        result
    }

    fn collect_one(
        &mut self,
        result: &mut Vec<Injection>,
        selector: &str,
        rule: &RawRule,
        owner: usize,
        repo: &Repo<'_>,
    ) {
        let matchers = create_matchers(selector);
        let rule_id = self.get_compiled_rule_id(rule, owner, repo);
        for m in matchers {
            result.push(Injection {
                matcher: m.matcher,
                priority: m.priority,
                rule_id,
            });
        }
    }

    /// `RuleFactory.getCompiledRuleId`.
    ///
    /// `owner` identifies the grammar instance `desc` belongs to: vscode-textmate clones every
    /// grammar it loads, so the same raw rule in two instances is two rules.
    fn get_compiled_rule_id(&mut self, desc: &RawRule, owner: usize, repo: &Repo<'_>) -> u32 {
        let key = (owner, std::ptr::from_ref(desc) as usize);
        if let Some(&id) = self.ids.get(&key) {
            return id;
        }
        let id = self.table.reserve();
        self.ids.insert(key, id);

        let name = desc.name.as_deref();
        let content_name = desc.content_name.as_deref();
        let rule = if let Some(m) = desc.match_.as_deref().filter(|s| !s.is_empty()) {
            let captures = self.compile_captures(desc.captures.as_ref(), owner, repo);
            Rule::new(
                name,
                None,
                RuleKind::Match {
                    regex: Arc::new(RegExpSource::new(m, id_i32(id))),
                    captures,
                    cache: None,
                },
            )
        } else if let Some(begin) = desc.begin.as_deref() {
            if let Some(while_) = desc.while_.as_deref().filter(|s| !s.is_empty()) {
                let begin_captures = self.compile_captures(
                    desc.begin_captures.as_ref().or(desc.captures.as_ref()),
                    owner,
                    repo,
                );
                let while_captures = self.compile_captures(
                    desc.while_captures.as_ref().or(desc.captures.as_ref()),
                    owner,
                    repo,
                );
                let PatternsResult {
                    patterns,
                    has_missing_patterns,
                } = self.compile_patterns(desc.patterns.as_deref().map(Vec::as_slice), owner, repo);
                let while_regex = Arc::new(RegExpSource::new(while_, WHILE_RULE_ID));
                Rule::new(
                    name,
                    content_name,
                    RuleKind::BeginWhile {
                        begin: Arc::new(RegExpSource::new(begin, id_i32(id))),
                        begin_captures,
                        while_has_back_references: while_regex.has_back_references,
                        while_regex,
                        while_captures,
                        patterns,
                        has_missing_patterns,
                        cache: None,
                        while_cache: None,
                    },
                )
            } else {
                let begin_captures = self.compile_captures(
                    desc.begin_captures.as_ref().or(desc.captures.as_ref()),
                    owner,
                    repo,
                );
                let end_captures = self.compile_captures(
                    desc.end_captures.as_ref().or(desc.captures.as_ref()),
                    owner,
                    repo,
                );
                let PatternsResult {
                    patterns,
                    has_missing_patterns,
                } = self.compile_patterns(desc.patterns.as_deref().map(Vec::as_slice), owner, repo);
                let end = Arc::new(RegExpSource::new(
                    desc.end.as_deref().unwrap_or(""),
                    END_RULE_ID,
                ));
                Rule::new(
                    name,
                    content_name,
                    RuleKind::BeginEnd {
                        begin: Arc::new(RegExpSource::new(begin, id_i32(id))),
                        begin_captures,
                        end_has_back_references: end.has_back_references,
                        end,
                        end_captures,
                        apply_end_pattern_last: desc.apply_end_pattern_last.unwrap_or(false),
                        patterns,
                        has_missing_patterns,
                        cache: None,
                    },
                )
            }
        } else {
            let merged;
            let repo = if let Some(r) = &desc.repository {
                merged = repo.merged(r, owner);
                &merged
            } else {
                repo
            };
            let PatternsResult {
                patterns,
                has_missing_patterns,
            } = match (&desc.patterns, &desc.include) {
                (Some(p), _) => self.compile_patterns(Some(p.as_slice()), owner, repo),
                (None, Some(include)) if !include.is_empty() => {
                    let synthetic = [RawRule {
                        include: Some(include.clone()),
                        ..RawRule::default()
                    }];
                    self.compile_patterns(Some(&synthetic), owner, repo)
                }
                (None, _) => self.compile_patterns(None, owner, repo),
            };
            Rule::new(
                name,
                content_name,
                RuleKind::IncludeOnly {
                    patterns,
                    has_missing_patterns,
                    cache: None,
                },
            )
        };
        self.table.set(id, rule);
        id
    }

    /// `_compileCaptures`: capture rules by capture number, `None` where unspecified.
    fn compile_captures(
        &mut self,
        captures: Option<&HashMap<String, RawRule>>,
        owner: usize,
        repo: &Repo<'_>,
    ) -> Captures {
        let Some(captures) = captures else {
            return Arc::from(Vec::new());
        };
        // Numeric order keeps rule ids deterministic across runs and grammar instances.
        let mut entries: Vec<(usize, &RawRule)> = captures
            .iter()
            .filter_map(|(k, v)| parse_int(k).map(|n| (n, v)))
            .collect();
        entries.sort_by_key(|(n, _)| *n);
        let maximum = entries.last().map_or(0, |(n, _)| *n);
        let mut r: Vec<Option<u32>> = vec![None; maximum + 1];
        for (n, capture) in entries {
            let retokenize = if capture.patterns.is_some() {
                self.get_compiled_rule_id(capture, owner, repo)
            } else {
                0
            };
            let id = self.table.reserve();
            self.table.set(
                id,
                Rule::new(
                    capture.name.as_deref(),
                    capture.content_name.as_deref(),
                    RuleKind::Capture {
                        retokenize_captured_with_rule_id: retokenize,
                    },
                ),
            );
            r[n] = Some(id);
        }
        r.into()
    }

    /// `_compilePatterns`.
    fn compile_patterns(
        &mut self,
        patterns: Option<&[RawRule]>,
        owner: usize,
        repo: &Repo<'_>,
    ) -> PatternsResult {
        let mut r: Vec<u32> = Vec::new();
        let count = patterns.map_or(0, <[RawRule]>::len);
        for pattern in patterns.unwrap_or_default() {
            let mut rule_id: Option<u32> = None;
            if let Some(include) = pattern.include.as_deref().filter(|s| !s.is_empty()) {
                match parse_include(include) {
                    IncludeReference::Base => {
                        let base = repo.base.clone();
                        rule_id =
                            Some(self.get_compiled_rule_id(&base.self_rule, oid(&base), repo));
                    }
                    IncludeReference::Self_ => {
                        let own = repo.owner.clone();
                        rule_id = Some(self.get_compiled_rule_id(&own.self_rule, oid(&own), repo));
                    }
                    IncludeReference::Relative(name) => {
                        if let Some((local_owner, local)) = repo.lookup(name) {
                            rule_id = Some(self.get_compiled_rule_id(local, local_owner, repo));
                        }
                    }
                    IncludeReference::TopLevel(scope) => {
                        if let Some(ext) = self.get_external_grammar(scope, Some(repo.base.clone()))
                        {
                            let ext_repo = Repo::of(&ext);
                            rule_id = Some(self.get_compiled_rule_id(
                                &ext.self_rule,
                                oid(&ext),
                                &ext_repo,
                            ));
                        }
                    }
                    IncludeReference::TopLevelRepository(scope, name) => {
                        if let Some(ext) = self.get_external_grammar(scope, Some(repo.base.clone()))
                            && let Some(rule) = ext.raw.repository.get(name)
                        {
                            let ext_repo = Repo::of(&ext);
                            rule_id = Some(self.get_compiled_rule_id(rule, oid(&ext), &ext_repo));
                        }
                    }
                }
            } else {
                rule_id = Some(self.get_compiled_rule_id(pattern, owner, repo));
            }

            if let Some(id) = rule_id {
                let skip = match &self.table.get(id).kind {
                    RuleKind::IncludeOnly {
                        patterns,
                        has_missing_patterns,
                        ..
                    }
                    | RuleKind::BeginEnd {
                        patterns,
                        has_missing_patterns,
                        ..
                    }
                    | RuleKind::BeginWhile {
                        patterns,
                        has_missing_patterns,
                        ..
                    } => *has_missing_patterns && patterns.is_empty(),
                    _ => false,
                };
                if skip {
                    continue;
                }
                r.push(id);
            }
        }
        PatternsResult {
            has_missing_patterns: count != r.len(),
            patterns: r,
        }
    }
}

fn oid(g: &Arc<Inited>) -> usize {
    Arc::as_ptr(g) as usize
}

fn id_i32(id: u32) -> i32 {
    i32::try_from(id).expect("rule id fits i32")
}

/// JS `parseInt(s, 10)`, restricted to non-negative integers; `None` for NaN.
fn parse_int(s: &str) -> Option<usize> {
    let digits: String = s
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}
