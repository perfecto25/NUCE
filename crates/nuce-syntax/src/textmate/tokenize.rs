// Ported from vscode-textmate `src/grammar/tokenizeString.ts` and the `LineTokens` /
// `TokenHandler` parts of `src/grammar/grammar.ts` (MIT, Copyright (c) Microsoft Corporation), at
// commit faa1ee7b.

//! The tokenization loop: scan for the earliest rule or injection match, push or pop rules,
//! apply captures, and emit tokens.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::compiler::Injection;
use super::encoded::{self, StandardTokenType};
use super::matcher::Selector;
use super::rule::{Captures, END_RULE_ID, RuleKind, RuleTable, WHILE_RULE_ID};
use super::scanner::FindResult;
use super::scope::{AttributedScopeStack, ScopeContext, StateStack};
use super::utils::{Capture, contains_rtl};

/// A limit on the time spent on one line.
///
/// The clock is read every `check_every` iterations of the scan loop (64 by default, as the
/// design specifies); tests that need a tight bound use 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeLimit {
    pub limit: Duration,
    pub check_every: u32,
}

impl TimeLimit {
    /// A limit checked every 64 iterations.
    #[must_use]
    pub fn new(limit: Duration) -> Self {
        Self {
            limit,
            check_every: 64,
        }
    }

    /// The same limit, checking the clock every `n` iterations.
    #[must_use]
    pub fn checking_every(mut self, n: u32) -> Self {
        self.check_every = n.max(1);
        self
    }
}

/// A token-type override from the grammar contribution's `tokenTypes`.
pub(crate) struct TokenTypeMatcher {
    pub matcher: Selector,
    pub token_type: StandardTokenType,
}

/// What the tokenizer needs from a grammar while it runs.
pub(crate) struct Engine<'a> {
    pub table: &'a mut RuleTable,
    pub scopes: &'a mut ScopeContext,
    pub injections: &'a [Injection],
    /// Identity of the string being tokenized, for the regex search caches.
    pub line_id: u64,
}

/// Collects the tokens of one line (`LineTokens`).
pub(crate) struct LineTokens<'a> {
    emit_binary: bool,
    overrides: &'a [TokenTypeMatcher],
    merge_equal_metadata: bool,
    last_token_end_index: usize,
    /// Scope mode: `(start, end, scopes)`.
    tokens: Vec<(usize, usize, Option<Arc<AttributedScopeStack>>)>,
    /// Binary mode: `(start, metadata)`.
    binary: Vec<(usize, u32)>,
}

impl<'a> LineTokens<'a> {
    pub(crate) fn new(
        emit_binary: bool,
        line_text: &str,
        overrides: &'a [TokenTypeMatcher],
    ) -> Self {
        Self {
            emit_binary,
            overrides,
            // Don't merge tokens if the line contains RTL characters.
            merge_equal_metadata: !contains_rtl(line_text),
            last_token_end_index: 0,
            tokens: Vec::new(),
            binary: Vec::new(),
        }
    }

    pub(crate) fn handle(&mut self, scopes: Option<&Arc<AttributedScopeStack>>, end_index: usize) {
        if self.last_token_end_index >= end_index {
            return;
        }
        let start = self.last_token_end_index;
        self.produce(scopes, start, end_index);
        self.last_token_end_index = end_index;
    }

    fn produce(&mut self, scopes: Option<&Arc<AttributedScopeStack>>, start: usize, end: usize) {
        if self.emit_binary {
            let mut metadata = scopes.map_or(0, |s| s.token_attributes());
            if !self.overrides.is_empty() {
                // Only generate the scope array when required.
                let names = scopes.map(|s| s.scope_names()).unwrap_or_default();
                for o in self.overrides {
                    if o.matcher.matches(&names) {
                        metadata = encoded::set(
                            metadata,
                            0,
                            Some(o.token_type),
                            encoded::font_style::NOT_SET,
                            0,
                            0,
                        );
                    }
                }
            }
            if self.merge_equal_metadata && self.binary.last().is_some_and(|t| t.1 == metadata) {
                // No need to push a token with the same metadata.
                return;
            }
            self.binary.push((start, metadata));
        } else {
            self.tokens.push((start, end, scopes.cloned()));
        }
    }

    /// `getResult`: tokens with scope names. Offsets are clamped to `line_len` (the line
    /// without the newline that was appended for tokenizing).
    pub(crate) fn scoped_result(
        mut self,
        stack: &StateStack,
        line_length: usize,
        line_len: usize,
    ) -> Vec<super::Token> {
        if self.tokens.last().is_some_and(|t| t.0 == line_length - 1) {
            // Pop the token produced for the newline.
            self.tokens.pop();
        }
        if self.tokens.is_empty() {
            self.tokens
                .push((0, line_length, stack.content_name_scopes().cloned()));
        }
        self.tokens
            .into_iter()
            .map(|(start, end, scopes)| super::Token {
                start: start.min(line_len),
                end: end.min(line_len),
                scopes: scopes.map(|s| s.scope_names()).unwrap_or_default(),
            })
            .collect()
    }

    /// `getBinaryResult`: `(start, metadata)` pairs flattened.
    pub(crate) fn binary_result(mut self, stack: &StateStack, line_length: usize) -> Vec<u32> {
        if self.binary.last().is_some_and(|t| t.0 == line_length - 1) {
            self.binary.pop();
        }
        if self.binary.is_empty() {
            let content = stack.content_name_scopes().cloned();
            self.binary.clear();
            self.produce(content.as_ref(), 0, line_length);
        }
        let mut out = Vec::with_capacity(self.binary.len() * 2);
        for (start, metadata) in self.binary {
            out.push(u32::try_from(start).unwrap_or(u32::MAX));
            out.push(metadata);
        }
        out
    }
}

struct IWhileCheckResult {
    stack: Arc<StateStack>,
    line_pos: usize,
    anchor_position: Option<usize>,
    is_first_line: bool,
}

/// `_tokenizeString`. Returns the end state and whether the time limit was hit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tokenize_string(
    e: &mut Engine<'_>,
    line: &str,
    mut is_first_line: bool,
    mut line_pos: usize,
    mut stack: Arc<StateStack>,
    handler: &mut LineTokens<'_>,
    check_while_conditions: bool,
    time_limit: Option<TimeLimit>,
) -> (Arc<StateStack>, bool) {
    let line_length = line.len();
    let mut anchor_position: Option<usize> = None;
    // Every string searched gets its own identity; a re-tokenized capture is a new string.
    let outer_line_id = e.line_id;
    e.line_id = super::scanner::new_line_id();

    if check_while_conditions {
        let r = check_while(e, line, is_first_line, line_pos, stack, handler);
        stack = r.stack;
        line_pos = r.line_pos;
        is_first_line = r.is_first_line;
        anchor_position = r.anchor_position;
    }

    let start_time = Instant::now();
    let mut iteration: u32 = 0;
    loop {
        if let Some(limit) = time_limit {
            if iteration.is_multiple_of(limit.check_every.max(1))
                && start_time.elapsed() > limit.limit
            {
                e.line_id = outer_line_id;
                return (stack, true);
            }
            iteration = iteration.wrapping_add(1);
        }

        let r = match_rule_or_injections(e, line, is_first_line, line_pos, &stack, anchor_position);
        let Some(MatchResult {
            capture_indices,
            matched_rule_id,
            ..
        }) = r
        else {
            // No match.
            handler.handle(stack.content_name_scopes(), line_length);
            break;
        };

        let has_advanced = capture_indices.first().is_some_and(|c| c.1 > line_pos);

        if matched_rule_id == END_RULE_ID {
            // We matched the `end` for this rule => pop it.
            let end_captures = match &e.table.get(stack.rule_id()).kind {
                RuleKind::BeginEnd { end_captures, .. } => end_captures.clone(),
                _ => Captures::from(Vec::new()),
            };
            handler.handle(stack.content_name_scopes(), capture_indices[0].0);
            if let Some(names) = stack.name_scopes() {
                stack = stack.with_content_name_scopes(names);
            }
            handle_captures(
                e,
                line,
                is_first_line,
                &stack,
                handler,
                &end_captures,
                &capture_indices,
            );
            handler.handle(stack.content_name_scopes(), capture_indices[0].1);

            // Pop.
            let popped = stack.clone();
            stack = popped.parent().cloned().unwrap_or_else(|| popped.clone());
            anchor_position = popped.anchor_pos();

            if !has_advanced && popped.enter_pos() == Some(line_pos) {
                // Grammar pushed & popped a rule without advancing.
                // See https://github.com/Microsoft/vscode-textmate/issues/12
                // Let's assume this was a mistake by the grammar author and the intent was to
                // continue in this state.
                stack = popped;
                handler.handle(stack.content_name_scopes(), line_length);
                break;
            }
        } else {
            // We matched a rule!
            let rule_id = u32::try_from(matched_rule_id).unwrap_or(0);
            handler.handle(stack.content_name_scopes(), capture_indices[0].0);

            let before_push = stack.clone();
            // Push the rule on the stack.
            let (scope_name, action) = {
                let rule = e.table.get(rule_id);
                let scope_name = rule.get_name(Some(line), Some(&capture_indices));
                let action = match &rule.kind {
                    RuleKind::BeginEnd {
                        begin_captures,
                        end,
                        end_has_back_references,
                        ..
                    } => Action::BeginEnd {
                        captures: begin_captures.clone(),
                        content_name: rule.get_content_name(line, &capture_indices),
                        resolved_end: end_has_back_references
                            .then(|| end.resolve_back_references(line, &capture_indices)),
                    },
                    RuleKind::BeginWhile {
                        begin_captures,
                        while_regex,
                        while_has_back_references,
                        ..
                    } => Action::BeginWhile {
                        captures: begin_captures.clone(),
                        content_name: rule.get_content_name(line, &capture_indices),
                        resolved_while: while_has_back_references
                            .then(|| while_regex.resolve_back_references(line, &capture_indices)),
                    },
                    RuleKind::Match { captures, .. } => Action::Match {
                        captures: captures.clone(),
                    },
                    RuleKind::IncludeOnly { .. }
                    | RuleKind::Capture { .. }
                    | RuleKind::Placeholder => {
                        // An include-only rule has no regex of its own and is never matched.
                        break;
                    }
                };
                (scope_name, action)
            };
            let content = stack
                .content_name_scopes()
                .cloned()
                .expect("a tokenizing state has scopes");
            let name_scopes = e.scopes.push_attributed(&content, scope_name.as_deref());
            stack = stack.push(
                rule_id,
                Some(line_pos),
                anchor_position,
                capture_indices[0].1 == line_length,
                None,
                Some(name_scopes.clone()),
                Some(name_scopes.clone()),
            );

            match action {
                Action::BeginEnd {
                    captures,
                    content_name,
                    resolved_end,
                } => {
                    handle_captures(
                        e,
                        line,
                        is_first_line,
                        &stack,
                        handler,
                        &captures,
                        &capture_indices,
                    );
                    handler.handle(stack.content_name_scopes(), capture_indices[0].1);
                    anchor_position = Some(capture_indices[0].1);

                    let content_scopes = e
                        .scopes
                        .push_attributed(&name_scopes, content_name.as_deref());
                    stack = stack.with_content_name_scopes(&content_scopes);

                    if let Some(end) = resolved_end {
                        stack = stack.with_end_rule(&end);
                    }

                    if !has_advanced && before_push.has_same_rule_as(&stack) {
                        // Grammar pushed the same rule without advancing.
                        stack = stack.parent().cloned().unwrap_or_else(|| stack.clone());
                        handler.handle(stack.content_name_scopes(), line_length);
                        break;
                    }
                }
                Action::BeginWhile {
                    captures,
                    content_name,
                    resolved_while,
                } => {
                    handle_captures(
                        e,
                        line,
                        is_first_line,
                        &stack,
                        handler,
                        &captures,
                        &capture_indices,
                    );
                    handler.handle(stack.content_name_scopes(), capture_indices[0].1);
                    anchor_position = Some(capture_indices[0].1);
                    let content_scopes = e
                        .scopes
                        .push_attributed(&name_scopes, content_name.as_deref());
                    stack = stack.with_content_name_scopes(&content_scopes);

                    if let Some(w) = resolved_while {
                        stack = stack.with_end_rule(&w);
                    }

                    if !has_advanced && before_push.has_same_rule_as(&stack) {
                        stack = stack.parent().cloned().unwrap_or_else(|| stack.clone());
                        handler.handle(stack.content_name_scopes(), line_length);
                        break;
                    }
                }
                Action::Match { captures } => {
                    handle_captures(
                        e,
                        line,
                        is_first_line,
                        &stack,
                        handler,
                        &captures,
                        &capture_indices,
                    );
                    handler.handle(stack.content_name_scopes(), capture_indices[0].1);
                    // Pop the rule immediately since it is a MatchRule.
                    stack = stack.parent().cloned().unwrap_or_else(|| stack.clone());

                    if !has_advanced {
                        // Grammar is not advancing, nor is it pushing/popping.
                        stack = stack.safe_pop();
                        handler.handle(stack.content_name_scopes(), line_length);
                        break;
                    }
                }
            }
        }

        if capture_indices[0].1 > line_pos {
            // Advance stream.
            line_pos = capture_indices[0].1;
            is_first_line = false;
        }
    }

    e.line_id = outer_line_id;
    (stack, false)
}

enum Action {
    BeginEnd {
        captures: Captures,
        content_name: Option<String>,
        resolved_end: Option<String>,
    },
    BeginWhile {
        captures: Captures,
        content_name: Option<String>,
        resolved_while: Option<String>,
    },
    Match {
        captures: Captures,
    },
}

/// `_checkWhileConditions`: walk the stack from bottom to top and check each `while`
/// condition. If one fails, cut off the stack above it. `while` matches may advance the line
/// position.
fn check_while(
    e: &mut Engine<'_>,
    line: &str,
    mut is_first_line: bool,
    mut line_pos: usize,
    mut stack: Arc<StateStack>,
    handler: &mut LineTokens<'_>,
) -> IWhileCheckResult {
    let mut anchor_position = if stack.begin_rule_captured_eol() {
        Some(0)
    } else {
        None
    };

    let mut while_rules: Vec<Arc<StateStack>> = Vec::new();
    let mut node = Some(stack.clone());
    while let Some(n) = node {
        if matches!(e.table.get(n.rule_id()).kind, RuleKind::BeginWhile { .. }) {
            while_rules.push(n.clone());
        }
        node = n.parent().cloned();
    }

    while let Some(while_stack) = while_rules.pop() {
        let (while_captures, scanner) = {
            let captures = match &e.table.get(while_stack.rule_id()).kind {
                RuleKind::BeginWhile { while_captures, .. } => while_captures.clone(),
                _ => Captures::from(Vec::new()),
            };
            let scanner = e.table.compile_while_ag(
                while_stack.rule_id(),
                while_stack.end_rule().map(|s| &**s),
                is_first_line,
                Some(line_pos) == anchor_position,
            );
            (captures, scanner)
        };
        match scanner.find_next_match(line, line_pos, e.line_id) {
            Some(FindResult { rule_id, captures }) => {
                if rule_id != WHILE_RULE_ID {
                    // We shouldn't end up here.
                    stack = while_stack
                        .parent()
                        .cloned()
                        .unwrap_or_else(|| while_stack.clone());
                    break;
                }
                if !captures.is_empty() {
                    handler.handle(while_stack.content_name_scopes(), captures[0].0);
                    handle_captures(
                        e,
                        line,
                        is_first_line,
                        &while_stack,
                        handler,
                        &while_captures,
                        &captures,
                    );
                    handler.handle(while_stack.content_name_scopes(), captures[0].1);
                    anchor_position = Some(captures[0].1);
                    if captures[0].1 > line_pos {
                        line_pos = captures[0].1;
                        is_first_line = false;
                    }
                }
            }
            None => {
                stack = while_stack
                    .parent()
                    .cloned()
                    .unwrap_or_else(|| while_stack.clone());
                break;
            }
        }
    }

    IWhileCheckResult {
        stack,
        line_pos,
        anchor_position,
        is_first_line,
    }
}

struct MatchResult {
    capture_indices: Arc<[Capture]>,
    matched_rule_id: i32,
    priority_match: bool,
}

/// `matchRuleOrInjections`.
fn match_rule_or_injections(
    e: &mut Engine<'_>,
    line: &str,
    is_first_line: bool,
    line_pos: usize,
    stack: &Arc<StateStack>,
    anchor_position: Option<usize>,
) -> Option<MatchResult> {
    // Look for a normal grammar rule.
    let match_result = match_rule(e, line, is_first_line, line_pos, stack, anchor_position);

    // Look for injected rules.
    if e.injections.is_empty() {
        return match_result;
    }
    let Some(injection_result) =
        match_injections(e, line, is_first_line, line_pos, stack, anchor_position)
    else {
        return match_result;
    };
    let Some(match_result) = match_result else {
        return Some(injection_result);
    };

    // Decide if `match_result` or `injection_result` should win.
    let match_score = match_result.capture_indices[0].0;
    let injection_score = injection_result.capture_indices[0].0;
    if injection_score < match_score
        || (injection_result.priority_match && injection_score == match_score)
    {
        return Some(injection_result);
    }
    Some(match_result)
}

/// `matchRule`.
fn match_rule(
    e: &mut Engine<'_>,
    line: &str,
    is_first_line: bool,
    line_pos: usize,
    stack: &Arc<StateStack>,
    anchor_position: Option<usize>,
) -> Option<MatchResult> {
    let scanner = e.table.compile_ag(
        stack.rule_id(),
        stack.end_rule().map(|s| &**s),
        is_first_line,
        Some(line_pos) == anchor_position,
    );
    scanner
        .find_next_match(line, line_pos, e.line_id)
        .map(|r| MatchResult {
            capture_indices: r.captures,
            matched_rule_id: r.rule_id,
            priority_match: false,
        })
}

/// `matchInjections`.
fn match_injections(
    e: &mut Engine<'_>,
    line: &str,
    is_first_line: bool,
    line_pos: usize,
    stack: &Arc<StateStack>,
    anchor_position: Option<usize>,
) -> Option<MatchResult> {
    // The lower the better.
    let mut best_match_rating = usize::MAX;
    let mut best: Option<(Arc<[Capture]>, i32)> = None;
    let mut best_priority: i8 = 0;

    let scopes = stack
        .content_name_scopes()
        .map(|s| s.scope_names())
        .unwrap_or_default();

    let injections = e.injections;
    for injection in injections {
        if !injection.matcher.matches(&scopes) {
            // Injection selector doesn't match the stack.
            continue;
        }
        let scanner = e.table.compile_ag(
            injection.rule_id,
            None,
            is_first_line,
            Some(line_pos) == anchor_position,
        );
        let Some(result) = scanner.find_next_match(line, line_pos, e.line_id) else {
            continue;
        };
        let rating = result.captures[0].0;
        if rating >= best_match_rating {
            // Injections are sorted by priority, so the previous injection had a better or
            // equal priority.
            continue;
        }
        best_match_rating = rating;
        best_priority = injection.priority;
        best = Some((result.captures, result.rule_id));
        if rating == line_pos {
            // No more need to look at the rest of the injections.
            break;
        }
    }

    best.map(|(capture_indices, matched_rule_id)| MatchResult {
        priority_match: best_priority == -1,
        capture_indices,
        matched_rule_id,
    })
}

struct LocalStackElement {
    scopes: Arc<AttributedScopeStack>,
    end_pos: usize,
}

/// `handleCaptures`.
fn handle_captures(
    e: &mut Engine<'_>,
    line: &str,
    is_first_line: bool,
    stack: &Arc<StateStack>,
    handler: &mut LineTokens<'_>,
    captures: &[Option<u32>],
    capture_indices: &[Capture],
) {
    if captures.is_empty() {
        return;
    }
    let len = captures.len().min(capture_indices.len());
    let mut local_stack: Vec<LocalStackElement> = Vec::new();
    let max_end = capture_indices[0].1;

    for i in 0..len {
        let Some(capture_rule_id) = captures[i] else {
            // Not interested.
            continue;
        };
        let (cs, ce) = capture_indices[i];
        if ce == cs {
            // Nothing really captured.
            continue;
        }
        if cs > max_end {
            // Capture going beyond consumed string.
            break;
        }

        // Pop captures while needed.
        while let Some(top) = local_stack.last() {
            if top.end_pos <= cs {
                handler.handle(Some(&top.scopes), top.end_pos);
                local_stack.pop();
            } else {
                break;
            }
        }

        if let Some(top) = local_stack.last() {
            handler.handle(Some(&top.scopes), cs);
        } else {
            handler.handle(stack.content_name_scopes(), cs);
        }

        let (retokenize, name, content_name) = {
            let rule = e.table.get(capture_rule_id);
            let retokenize = match rule.kind {
                RuleKind::Capture {
                    retokenize_captured_with_rule_id,
                } => retokenize_captured_with_rule_id,
                _ => 0,
            };
            let name = rule.get_name(Some(line), Some(capture_indices));
            let content_name = if retokenize != 0 {
                rule.get_content_name(line, capture_indices)
            } else {
                None
            };
            (retokenize, name, content_name)
        };

        if retokenize != 0 {
            // The capture requires additional matching.
            let content = stack
                .content_name_scopes()
                .cloned()
                .expect("a tokenizing state has scopes");
            let name_scopes = e.scopes.push_attributed(&content, name.as_deref());
            let content_scopes = e
                .scopes
                .push_attributed(&name_scopes, content_name.as_deref());
            let stack_clone = stack.push(
                retokenize,
                Some(cs),
                None,
                false,
                None,
                Some(name_scopes),
                Some(content_scopes),
            );
            tokenize_string(
                e,
                &line[..ce],
                is_first_line && cs == 0,
                cs,
                stack_clone,
                handler,
                false,
                None, // no time limit
            );
            continue;
        }

        if let Some(scope_name) = name {
            // Push.
            let base = match local_stack.last() {
                Some(top) => top.scopes.clone(),
                None => stack
                    .content_name_scopes()
                    .cloned()
                    .expect("a tokenizing state has scopes"),
            };
            let scopes = e.scopes.push_attributed(&base, Some(&scope_name));
            local_stack.push(LocalStackElement {
                scopes,
                end_pos: ce,
            });
        }
    }

    while let Some(top) = local_stack.pop() {
        handler.handle(Some(&top.scopes), top.end_pos);
    }
}
