// Ported from vscode-textmate `src/rule.ts` (Rule, MatchRule, IncludeOnlyRule, BeginEndRule,
// BeginWhileRule, RegExpSource, RegExpSourceList, CompiledRule) (MIT, Copyright (c) Microsoft
// Corporation), at commit faa1ee7b. `RuleFactory` is in `compiler.rs`.

//! Compiled rules and their regular expressions, with the anchor-variant caching of
//! vscode-textmate: each pattern list compiles at most once per `\A`/`\G` combination.

use std::sync::Arc;

use std::sync::{Mutex, OnceLock};

use onig::{MatchParam, Regex, Region, SearchOptions};

use super::scanner::{CompiledRule, compile};
use super::utils::{Capture, escape_regexp_characters, has_captures, replace_captures};

/// The rule id that stands for "the `end` regexp matched".
pub(crate) const END_RULE_ID: i32 = -1;
/// The rule id that stands for "the `while` regexp matched".
pub(crate) const WHILE_RULE_ID: i32 = -2;

struct AnchorCache {
    a0_g0: String,
    a0_g1: String,
    a1_g0: String,
    a1_g1: String,
}

/// A regular expression source with its `\A`/`\G` variants (`RegExpSource`).
pub(crate) struct RegExpSource {
    pub source: String,
    pub rule_id: i32,
    pub has_anchor: bool,
    pub has_back_references: bool,
    anchor_cache: Option<Box<AnchorCache>>,
    /// Compiled regexes, shared by every pattern list and anchor variant that uses this
    /// source. Slot 0 serves all variants of a source without anchors; otherwise the slot is
    /// `2 * allow_a + allow_g`.
    regexes: [OnceLock<CachedRegex>; 4],
}

/// Whether the source contains an unescaped `\G`: such a regex depends on the search start and
/// is never served from the search cache (vscode-oniguruma's `hasGAnchor`).
fn has_g_anchor(source: &str) -> bool {
    let b = source.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            if b[i + 1] == b'G' {
                return true;
            }
            i += 1;
        }
        i += 1;
    }
    false
}

/// The last search of a regex: which line, from where, and what it found.
#[derive(Default)]
pub(crate) struct SearchCache {
    /// Identity of the searched string (0: nothing cached).
    line_id: u64,
    position: usize,
    result: Option<Arc<[Capture]>>,
}

/// A compiled regex with vscode-oniguruma's per-regex search cache (`OnigRegExp::Search`).
pub(crate) struct CachedRegex {
    regex: Regex,
    has_g_anchor: bool,
    cache: Mutex<SearchCache>,
}

impl CachedRegex {
    /// Search `text` from `start`. `line_id` identifies the string: results are reused only
    /// for the same string, never by comparing contents. Returns the captures of the first
    /// match at or after `start`.
    ///
    /// The cache rule is vscode-oniguruma's: with no `\G` in the regex, a result from an
    /// earlier-or-equal start position is still the answer if it was "no match" or if the
    /// match begins at or after `start`.
    pub(crate) fn search(
        &self,
        text: &str,
        start: usize,
        line_id: u64,
        region: &mut Region,
    ) -> Option<Arc<[Capture]>> {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.has_g_anchor
            && cache.line_id == line_id
            && cache.position <= start
            && cache.result.as_ref().is_none_or(|r| r[0].0 >= start)
        {
            return cache.result.clone();
        }
        let found = self
            .regex
            .search_with_param(
                text,
                start,
                text.len(),
                SearchOptions::SEARCH_OPTION_NONE,
                Some(region),
                MatchParam::default(),
            )
            .ok()
            .flatten();
        let result: Option<Arc<[Capture]>> = found.map(|_| {
            (0..region.len())
                .map(|i| region.pos(i).unwrap_or((0, 0)))
                .collect()
        });
        cache.line_id = line_id;
        cache.position = start;
        cache.result.clone_from(&result);
        result
    }
}

/// `HAS_BACK_REFERENCES = /\\(\d+)/`: any backslash followed by a digit.
fn has_back_references(source: &str) -> bool {
    let b = source.as_bytes();
    b.windows(2).any(|w| w[0] == b'\\' && w[1].is_ascii_digit())
}

impl RegExpSource {
    pub(crate) fn new(reg_exp_source: &str, rule_id: i32) -> Self {
        let (source, has_anchor) = if reg_exp_source.is_empty() {
            (String::new(), false)
        } else {
            let bytes = reg_exp_source.as_bytes();
            let len = bytes.len();
            let mut last_pushed = 0;
            let mut output = String::new();
            let mut has_anchor = false;
            let mut pos = 0;
            while pos < len {
                if bytes[pos] == b'\\' && pos + 1 < len {
                    let next = bytes[pos + 1];
                    if next == b'z' {
                        output.push_str(&reg_exp_source[last_pushed..pos]);
                        output.push_str("$(?!\\n)(?<!\\n)");
                        last_pushed = pos + 2;
                    } else if next == b'A' || next == b'G' {
                        has_anchor = true;
                    }
                    pos += 1;
                }
                pos += 1;
            }
            if last_pushed == 0 {
                (reg_exp_source.to_string(), has_anchor)
            } else {
                output.push_str(&reg_exp_source[last_pushed..]);
                (output, has_anchor)
            }
        };
        let anchor_cache = has_anchor.then(|| Box::new(build_anchor_cache(&source)));
        let has_back_references = has_back_references(&source);
        Self {
            source,
            rule_id,
            has_anchor,
            has_back_references,
            anchor_cache,
            regexes: Default::default(),
        }
    }

    /// The compiled regex for an anchor variant, compiling it on first use.
    pub(crate) fn regex(&self, allow_a: bool, allow_g: bool) -> &CachedRegex {
        let slot = if self.has_anchor {
            usize::from(allow_a) * 2 + usize::from(allow_g)
        } else {
            0
        };
        self.regexes[slot].get_or_init(|| {
            let text = self.resolve_anchors(allow_a, allow_g);
            CachedRegex {
                regex: compile(text),
                has_g_anchor: has_g_anchor(text),
                cache: Mutex::new(SearchCache::default()),
            }
        })
    }

    /// `clone()`: a fresh source parsed from this one's current text.
    pub(crate) fn clone_source(&self) -> Self {
        Self::new(&self.source, self.rule_id)
    }

    /// `setSource` on a private copy: same anchor/back-reference flags, new text.
    pub(crate) fn with_source(&self, new_source: &str) -> Self {
        Self {
            source: new_source.to_string(),
            rule_id: self.rule_id,
            has_anchor: self.has_anchor,
            has_back_references: self.has_back_references,
            anchor_cache: self
                .has_anchor
                .then(|| Box::new(build_anchor_cache(new_source))),
            regexes: Default::default(),
        }
    }

    /// `resolveBackReferences`: replace `\N` by the escaped text of capture `N`.
    pub(crate) fn resolve_back_references(&self, line: &str, captures: &[Capture]) -> String {
        let src = self.source.as_bytes();
        let mut out = String::with_capacity(self.source.len());
        let mut last = 0;
        let mut i = 0;
        while i < src.len() {
            if src[i] == b'\\' && i + 1 < src.len() && src[i + 1].is_ascii_digit() {
                let start = i + 1;
                let mut end = start;
                while end < src.len() && src[end].is_ascii_digit() {
                    end += 1;
                }
                out.push_str(&self.source[last..i]);
                let index = self.source[start..end].parse::<usize>().ok();
                if let Some(&(s, e)) = index.and_then(|n| captures.get(n)) {
                    out.push_str(&escape_regexp_characters(&line[s..e]));
                }
                last = end;
                i = end;
            } else {
                i += 1;
            }
        }
        out.push_str(&self.source[last..]);
        out
    }

    /// `resolveAnchors`.
    pub(crate) fn resolve_anchors(&self, allow_a: bool, allow_g: bool) -> &str {
        match (&self.anchor_cache, allow_a, allow_g) {
            (None, _, _) => &self.source,
            (Some(c), true, true) => &c.a1_g1,
            (Some(c), true, false) => &c.a1_g0,
            (Some(c), false, true) => &c.a0_g1,
            (Some(c), false, false) => &c.a0_g0,
        }
    }
}

/// `_buildAnchorCache`: `\A` and `\G` are kept where allowed and replaced by an escaped U+FFFF
/// (which matches nothing) where not.
fn build_anchor_cache(source: &str) -> AnchorCache {
    let bytes = source.as_bytes();
    let mut a0_g0 = Vec::with_capacity(bytes.len() + 8);
    let mut a0_g1 = Vec::with_capacity(bytes.len() + 8);
    let mut a1_g0 = Vec::with_capacity(bytes.len() + 8);
    let mut a1_g1 = Vec::with_capacity(bytes.len() + 8);
    const NEVER: &[u8] = "\u{FFFF}".as_bytes();
    let len = bytes.len();
    let mut pos = 0;
    while pos < len {
        let ch = bytes[pos];
        for v in [&mut a0_g0, &mut a0_g1, &mut a1_g0, &mut a1_g1] {
            v.push(ch);
        }
        if ch == b'\\' && pos + 1 < len {
            let next = bytes[pos + 1];
            match next {
                b'A' => {
                    a0_g0.extend_from_slice(NEVER);
                    a0_g1.extend_from_slice(NEVER);
                    a1_g0.push(b'A');
                    a1_g1.push(b'A');
                }
                b'G' => {
                    a0_g0.extend_from_slice(NEVER);
                    a0_g1.push(b'G');
                    a1_g0.extend_from_slice(NEVER);
                    a1_g1.push(b'G');
                }
                _ => {
                    for v in [&mut a0_g0, &mut a0_g1, &mut a1_g0, &mut a1_g1] {
                        v.push(next);
                    }
                }
            }
            pos += 1;
        }
        pos += 1;
    }
    // Every replacement is whole characters, so the result is valid UTF-8.
    let s = |v: Vec<u8>| String::from_utf8(v).unwrap_or_default();
    AnchorCache {
        a0_g0: s(a0_g0),
        a0_g1: s(a0_g1),
        a1_g0: s(a1_g0),
        a1_g1: s(a1_g1),
    }
}

struct Item {
    source: Arc<RegExpSource>,
    rule_id: i32,
}

/// A list of regexes compiled together (`RegExpSourceList`), cached per anchor variant.
#[derive(Default)]
pub(crate) struct RegExpSourceList {
    items: Vec<Item>,
    has_anchors: bool,
    cached: Option<Arc<CompiledRule>>,
    anchor_cache: [Option<Arc<CompiledRule>>; 4],
}

impl RegExpSourceList {
    pub(crate) fn push(&mut self, item: Arc<RegExpSource>) {
        self.has_anchors |= item.has_anchor;
        let rule_id = item.rule_id;
        self.items.push(Item {
            source: item,
            rule_id,
        });
    }

    pub(crate) fn unshift(&mut self, item: Arc<RegExpSource>) {
        self.has_anchors |= item.has_anchor;
        let rule_id = item.rule_id;
        self.items.insert(
            0,
            Item {
                source: item,
                rule_id,
            },
        );
    }

    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    fn dispose_caches(&mut self) {
        self.cached = None;
        self.anchor_cache = [None, None, None, None];
    }

    /// `setSource`: replace the text of item `index`, busting the caches if it differs.
    pub(crate) fn set_source(&mut self, index: usize, new_source: &str) {
        if self.items[index].source.source != new_source {
            self.dispose_caches();
            let replaced = self.items[index].source.with_source(new_source);
            self.items[index].source = Arc::new(replaced);
        }
    }

    fn compile(&mut self) -> Arc<CompiledRule> {
        if let Some(c) = &self.cached {
            return c.clone();
        }
        let sources = self.items.iter().map(|i| i.source.clone()).collect();
        let rules = self.items.iter().map(|i| i.rule_id).collect();
        let c = Arc::new(CompiledRule::new(sources, rules, true, true));
        self.cached = Some(c.clone());
        c
    }

    /// `compileAG`.
    pub(crate) fn compile_ag(&mut self, allow_a: bool, allow_g: bool) -> Arc<CompiledRule> {
        if !self.has_anchors {
            return self.compile();
        }
        let slot = usize::from(allow_a) * 2 + usize::from(allow_g);
        if let Some(c) = &self.anchor_cache[slot] {
            return c.clone();
        }
        let sources = self.items.iter().map(|i| i.source.clone()).collect();
        let rules = self.items.iter().map(|i| i.rule_id).collect();
        let c = Arc::new(CompiledRule::new(sources, rules, allow_a, allow_g));
        self.anchor_cache[slot] = Some(c.clone());
        c
    }
}

/// Capture rules by capture number (`None` where the grammar names no rule). Shared, so that
/// the tokenizer can hold them while it compiles more rules.
pub(crate) type Captures = Arc<[Option<u32>]>;

/// What a rule does (`MatchRule`, `IncludeOnlyRule`, `BeginEndRule`, `BeginWhileRule`,
/// `CaptureRule`).
pub(crate) enum RuleKind {
    /// Reserved while the rule is being built (cyclic includes see this).
    Placeholder,
    Capture {
        /// 0, or the rule that re-tokenizes the captured text.
        retokenize_captured_with_rule_id: u32,
    },
    Match {
        regex: Arc<RegExpSource>,
        captures: Captures,
        cache: Option<RegExpSourceList>,
    },
    IncludeOnly {
        patterns: Vec<u32>,
        has_missing_patterns: bool,
        cache: Option<RegExpSourceList>,
    },
    BeginEnd {
        begin: Arc<RegExpSource>,
        begin_captures: Captures,
        end: Arc<RegExpSource>,
        end_has_back_references: bool,
        end_captures: Captures,
        apply_end_pattern_last: bool,
        patterns: Vec<u32>,
        has_missing_patterns: bool,
        cache: Option<RegExpSourceList>,
    },
    BeginWhile {
        begin: Arc<RegExpSource>,
        begin_captures: Captures,
        while_regex: Arc<RegExpSource>,
        while_has_back_references: bool,
        while_captures: Captures,
        patterns: Vec<u32>,
        has_missing_patterns: bool,
        cache: Option<RegExpSourceList>,
        while_cache: Option<RegExpSourceList>,
    },
}

/// A compiled rule: the name templates and the kind.
pub(crate) struct Rule {
    name: Option<String>,
    name_is_capturing: bool,
    content_name: Option<String>,
    content_name_is_capturing: bool,
    pub kind: RuleKind,
}

impl Rule {
    pub(crate) fn new(name: Option<&str>, content_name: Option<&str>, kind: RuleKind) -> Self {
        // `name || null`: an empty name is no name.
        let name = name.filter(|s| !s.is_empty()).map(str::to_string);
        let content_name = content_name.filter(|s| !s.is_empty()).map(str::to_string);
        Self {
            name_is_capturing: name.as_deref().is_some_and(has_captures),
            content_name_is_capturing: content_name.as_deref().is_some_and(has_captures),
            name,
            content_name,
            kind,
        }
    }

    pub(crate) fn placeholder() -> Self {
        Self::new(None, None, RuleKind::Placeholder)
    }

    /// `getName`.
    pub(crate) fn get_name(
        &self,
        line: Option<&str>,
        captures: Option<&[Capture]>,
    ) -> Option<String> {
        let name = self.name.as_deref()?;
        match (self.name_is_capturing, line, captures) {
            (true, Some(l), Some(c)) => Some(replace_captures(name, l, c)),
            _ => Some(name.to_string()),
        }
    }

    /// `getContentName`.
    pub(crate) fn get_content_name(&self, line: &str, captures: &[Capture]) -> Option<String> {
        let name = self.content_name.as_deref()?;
        if self.content_name_is_capturing {
            Some(replace_captures(name, line, captures))
        } else {
            Some(name.to_string())
        }
    }
}

/// All rules of a grammar, indexed by rule id (0 is unused).
pub(crate) struct RuleTable {
    rules: Vec<Rule>,
}

impl RuleTable {
    pub(crate) fn new() -> Self {
        Self {
            rules: vec![Rule::placeholder()],
        }
    }

    /// `registerRule` step one: reserve the next id.
    pub(crate) fn reserve(&mut self) -> u32 {
        let id = u32::try_from(self.rules.len()).expect("rule count fits u32");
        self.rules.push(Rule::placeholder());
        id
    }

    pub(crate) fn set(&mut self, id: u32, rule: Rule) {
        self.rules[id as usize] = rule;
    }

    pub(crate) fn get(&self, id: u32) -> &Rule {
        &self.rules[id as usize]
    }

    /// `collectPatterns`: the regexes a rule contributes to a pattern list.
    ///
    /// `visiting` holds the include-only rules being expanded: a cyclic include chain
    /// contributes nothing (upstream recurses forever).
    fn collect_patterns(&self, id: u32, out: &mut RegExpSourceList, visiting: &mut Vec<u32>) {
        match &self.rules[id as usize].kind {
            RuleKind::Match { regex, .. } => out.push(regex.clone()),
            RuleKind::IncludeOnly { patterns, .. } => {
                if visiting.contains(&id) {
                    return;
                }
                visiting.push(id);
                for &p in patterns {
                    self.collect_patterns(p, out, visiting);
                }
                visiting.pop();
            }
            RuleKind::BeginEnd { begin, .. } | RuleKind::BeginWhile { begin, .. } => {
                out.push(begin.clone());
            }
            RuleKind::Capture { .. } | RuleKind::Placeholder => {}
        }
    }

    fn collect_children(&self, patterns: &[u32], out: &mut RegExpSourceList) {
        let mut visiting = Vec::new();
        for &p in patterns {
            self.collect_patterns(p, out, &mut visiting);
        }
    }

    /// `compileAG` of a rule: the scanner for the rule's patterns, with `end_regex_source`
    /// as the resolved `end` for `begin`/`end` rules with back-references.
    pub(crate) fn compile_ag(
        &mut self,
        id: u32,
        end_regex_source: Option<&str>,
        allow_a: bool,
        allow_g: bool,
    ) -> Arc<CompiledRule> {
        // Build the list first (immutable borrow of the table), then store it.
        let needs_list = match &self.rules[id as usize].kind {
            RuleKind::Match { cache, .. }
            | RuleKind::IncludeOnly { cache, .. }
            | RuleKind::BeginEnd { cache, .. }
            | RuleKind::BeginWhile { cache, .. } => cache.is_none(),
            RuleKind::Capture { .. } | RuleKind::Placeholder => return unsupported(),
        };
        if needs_list {
            let list = self.build_list(id);
            match &mut self.rules[id as usize].kind {
                RuleKind::Match { cache, .. }
                | RuleKind::IncludeOnly { cache, .. }
                | RuleKind::BeginEnd { cache, .. }
                | RuleKind::BeginWhile { cache, .. } => *cache = Some(list),
                _ => {}
            }
        }
        match &mut self.rules[id as usize].kind {
            RuleKind::Match { cache, .. }
            | RuleKind::IncludeOnly { cache, .. }
            | RuleKind::BeginWhile { cache, .. } => cache
                .as_mut()
                .expect("list was built")
                .compile_ag(allow_a, allow_g),
            RuleKind::BeginEnd {
                end,
                apply_end_pattern_last,
                cache,
                ..
            } => {
                let list = cache.as_mut().expect("list was built");
                if end.has_back_references {
                    let index = if *apply_end_pattern_last {
                        list.len() - 1
                    } else {
                        0
                    };
                    list.set_source(index, end_regex_source.unwrap_or(""));
                }
                list.compile_ag(allow_a, allow_g)
            }
            RuleKind::Capture { .. } | RuleKind::Placeholder => unsupported(),
        }
    }

    fn build_list(&self, id: u32) -> RegExpSourceList {
        let mut list = RegExpSourceList::default();
        match &self.rules[id as usize].kind {
            RuleKind::Match { regex, .. } => list.push(regex.clone()),
            RuleKind::IncludeOnly { patterns, .. } | RuleKind::BeginWhile { patterns, .. } => {
                self.collect_children(patterns, &mut list);
            }
            RuleKind::BeginEnd {
                end,
                apply_end_pattern_last,
                patterns,
                ..
            } => {
                self.collect_children(patterns, &mut list);
                let end_item = if end.has_back_references {
                    Arc::new(end.clone_source())
                } else {
                    end.clone()
                };
                if *apply_end_pattern_last {
                    list.push(end_item);
                } else {
                    list.unshift(end_item);
                }
            }
            RuleKind::Capture { .. } | RuleKind::Placeholder => {}
        }
        list
    }

    /// `compileWhileAG` of a `begin`/`while` rule.
    pub(crate) fn compile_while_ag(
        &mut self,
        id: u32,
        end_regex_source: Option<&str>,
        allow_a: bool,
        allow_g: bool,
    ) -> Arc<CompiledRule> {
        let RuleKind::BeginWhile {
            while_regex,
            while_cache,
            ..
        } = &mut self.rules[id as usize].kind
        else {
            return unsupported();
        };
        if while_cache.is_none() {
            let mut list = RegExpSourceList::default();
            list.push(if while_regex.has_back_references {
                Arc::new(while_regex.clone_source())
            } else {
                while_regex.clone()
            });
            *while_cache = Some(list);
        }
        let list = while_cache.as_mut().expect("list was built");
        if while_regex.has_back_references {
            list.set_source(0, end_regex_source.unwrap_or(""));
        }
        list.compile_ag(allow_a, allow_g)
    }
}

fn unsupported() -> Arc<CompiledRule> {
    // `CaptureRule.compile` throws "Not supported!" upstream; this cannot be reached because
    // capture rules are never on a rule stack.
    unreachable!("capture rules have no patterns")
}
