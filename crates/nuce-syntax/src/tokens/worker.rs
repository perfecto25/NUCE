// Ported from VS Code `src/vs/editor/common/model/textModelTokens.ts` (`TokenizerWithStateStore`,
// `tokenizeHeuristically`, `guessStartState`, `findLikelyRelevantLines`,
// `DefaultBackgroundTokenizer`) and the version handling of
// `src/vs/workbench/services/textMate/browser/backgroundTokenization/` (MIT, Copyright (c)
// Microsoft Corporation), at tag 1.149.0.

//! The tokenizer worker: everything that runs the grammar.
//!
//! [`WorkerCore`] owns the end states and the invalid lines. It runs on a worker thread, or in
//! [`WorkerMode::Manual`] on the caller's thread one batch per
//! [`TokenizedDocument::run_worker_step`](super::TokenizedDocument::run_worker_step). It is the
//! only code that calls the tokenizer or loads a grammar, and both assert that they run inside
//! a worker scope, so a tokenizer call from the UI thread fails loudly in every build.
//!
//! **Protocol.** The UI sends [`ToWorker`] messages and receives [`Batch`]es tagged with the
//! document version they were computed for. The UI applies only batches of its current version.
//! The worker's own bookkeeping would otherwise lose lines whose batch the UI dropped, so each
//! accurate batch gets a sequence number, each edit message carries the highest sequence the
//! UI applied, and the worker invalidates every batch it posted beyond that before it applies
//! the edit.

use std::cell::Cell;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use nuce_text::TextBuffer;

use super::line::{self, LineTokens};
use super::state::StateStore;
use super::{RegistryHandle, Waker};
use crate::languages::LanguageId;
use crate::textmate::{LineTokenizer, StateStack, encoded};

/// How much one worker step tokenizes.
#[derive(Clone, Copy, Debug)]
pub struct TokenizerTuning {
    /// Lines per forward batch (1,000).
    pub batch_lines: u32,
    /// Time per forward batch (2 ms).
    pub batch_time: Duration,
}

impl Default for TokenizerTuning {
    fn default() -> Self {
        Self {
            batch_lines: 1000,
            batch_time: Duration::from_millis(2),
        }
    }
}

/// Counters shared between the document and its worker.
#[derive(Default)]
pub(crate) struct Stats {
    /// Lines tokenized by forward (accurate) batches.
    pub(crate) lines_tokenized: AtomicU64,
    /// Lines tokenized by heuristic batches.
    pub(crate) heuristic_lines: AtomicU64,
}

/// One edit as the worker's state store sees it: `old_len` lines from `start` became
/// `new_len` lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineChange {
    pub(crate) start: u32,
    pub(crate) old_len: u32,
    pub(crate) new_len: u32,
}

/// A message from the UI to the worker.
pub(crate) enum ToWorker {
    /// The document changed: `changes` are applied in order, then `snapshot` is the text.
    Edit {
        version: u64,
        snapshot: TextBuffer,
        changes: Vec<LineChange>,
        /// The highest accurate batch sequence the UI applied.
        acked_seq: u64,
    },
    /// The visible lines.
    Viewport(Range<u32>),
}

/// Tokens computed by the worker.
pub(crate) struct Batch {
    /// The document version the tokens were computed for.
    pub(crate) version: u64,
    /// Sequence of an accurate batch; 0 for heuristic batches.
    pub(crate) seq: u64,
    pub(crate) heuristic: bool,
    /// Ascending lines with their tokens.
    pub(crate) lines: Vec<(u32, LineTokens)>,
    /// With accurate batches: no line is invalid after this batch.
    pub(crate) all_valid: bool,
}

thread_local! {
    static WORKER_SCOPE: Cell<u32> = const { Cell::new(0) };
}

/// Marks the current thread as running worker code for as long as it lives.
pub(crate) struct WorkerScope(());

impl WorkerScope {
    pub(crate) fn enter() -> Self {
        WORKER_SCOPE.with(|c| c.set(c.get() + 1));
        Self(())
    }
}

impl Drop for WorkerScope {
    fn drop(&mut self) {
        WORKER_SCOPE.with(|c| c.set(c.get() - 1));
    }
}

/// Panics unless the current thread is running worker code.
fn assert_in_worker(what: &str) {
    assert!(
        WORKER_SCOPE.with(Cell::get) > 0,
        "{what} must run on the tokenizer worker, never on the UI thread"
    );
}

/// Runs the grammar on one line. Only reachable from the worker.
fn tokenize_checked(
    tokenizer: &LineTokenizer,
    line: &str,
    state: &Arc<StateStack>,
    out_len: u32,
) -> (LineTokens, Arc<StateStack>) {
    assert_in_worker("tokenizing a line");
    #[cfg(feature = "counters")]
    crate::counters::record_tokenize_call();
    let r = tokenizer.tokenize(line, state);
    let default = encoded::null_token(tokenizer.grammar().initial_language());
    (line::massage(&r.tokens, out_len, default), r.end_state)
}

pub(crate) struct WorkerCore {
    registry: RegistryHandle,
    language: LanguageId,
    tokenizer: Option<LineTokenizer>,
    /// The grammar could not be loaded: there is nothing to do.
    dead: bool,
    snapshot: TextBuffer,
    version: u64,
    store: StateStore,
    viewport: Range<u32>,
    /// `(version, viewport)` the heuristic pass was last considered for.
    heuristic_key: Option<(u64, Range<u32>)>,
    /// Version for which an all-valid batch has been posted.
    reported_valid: Option<u64>,
    seq: u64,
    /// Accurate batches posted since the last edit message, with their line runs.
    log: Vec<(u64, Vec<Range<u32>>)>,
    tuning: TokenizerTuning,
    stats: Arc<Stats>,
    tx: Sender<Batch>,
    waker: Waker,
    /// The UI dropped the receiving end.
    closed: bool,
}

impl WorkerCore {
    pub(crate) fn new(
        registry: RegistryHandle,
        language: LanguageId,
        snapshot: TextBuffer,
        tuning: TokenizerTuning,
        stats: Arc<Stats>,
        tx: Sender<Batch>,
        waker: Waker,
    ) -> Self {
        let store = StateStore::new(snapshot.line_count());
        Self {
            registry,
            language,
            tokenizer: None,
            dead: false,
            snapshot,
            version: 0,
            store,
            viewport: 0..0,
            heuristic_key: None,
            reported_valid: None,
            seq: 0,
            log: Vec::new(),
            tuning,
            stats,
            tx,
            waker,
            closed: false,
        }
    }

    pub(crate) fn handle(&mut self, msg: ToWorker) {
        match msg {
            ToWorker::Viewport(v) => self.viewport = v,
            ToWorker::Edit {
                version,
                snapshot,
                changes,
                acked_seq,
            } => {
                // Batches the UI never applied: their lines are not tokenized as far as the
                // UI knows. The coordinates are still those they were posted in.
                for (seq, runs) in std::mem::take(&mut self.log) {
                    if seq > acked_seq {
                        for r in runs {
                            self.store.invalidate(r.start, r.end);
                        }
                    }
                }
                for c in changes {
                    self.store.accept_change(c.start, c.old_len, c.new_len);
                }
                if self.store.line_count() != snapshot.line_count() {
                    // The edits do not add up to the new text: start over.
                    self.store.reset(snapshot.line_count());
                }
                self.snapshot = snapshot;
                self.version = version;
            }
        }
    }

    /// Whether [`Self::step`] has something to do.
    pub(crate) fn has_work(&self) -> bool {
        if self.dead || self.closed {
            return false;
        }
        !self.store.all_valid()
            || self.reported_valid != Some(self.version)
            || self.heuristic_key != Some((self.version, self.viewport.clone()))
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    fn ensure_tokenizer(&mut self) {
        if self.tokenizer.is_some() || self.dead {
            return;
        }
        assert_in_worker("loading a grammar");
        match self
            .registry
            .get()
            .grammar_for_language(self.language.as_str())
        {
            Some(g) => self.tokenizer = Some(LineTokenizer::new(g)),
            None => self.dead = true,
        }
    }

    /// One unit of work: the heuristic pass for the viewport, else one forward batch, else
    /// the report that everything is valid. Returns false when there was nothing to do.
    pub(crate) fn step(&mut self) -> bool {
        if self.closed {
            return false;
        }
        let _scope = WorkerScope::enter();
        self.ensure_tokenizer();
        if self.dead {
            return false;
        }

        let key = (self.version, self.viewport.clone());
        if self.heuristic_key.as_ref() != Some(&key) {
            self.heuristic_key = Some(key);
            let runs = self.heuristic_runs();
            if !runs.is_empty() {
                self.post_heuristic(&runs);
                return true;
            }
        }
        if !self.store.all_valid() {
            self.forward_batch();
            return true;
        }
        if self.reported_valid != Some(self.version) {
            self.reported_valid = Some(self.version);
            self.post_accurate(Vec::new(), true);
            return true;
        }
        false
    }

    // --- forward pass ---

    fn forward_batch(&mut self) {
        let started = Instant::now();
        let initial = self
            .tokenizer
            .as_ref()
            .expect("tokenizer loaded")
            .initial_state();
        let mut lines: Vec<(u32, LineTokens)> = Vec::new();
        while let Some(n) = self.store.first_invalid() {
            if n >= self.snapshot.line_count() {
                // Cannot happen; do not loop on it.
                self.store.reset(self.snapshot.line_count());
                break;
            }
            let start = self
                .store
                .start_state(n, &initial)
                .unwrap_or_else(|| initial.clone());
            let text = self.snapshot.line(n);
            let (tokens, end) = tokenize_checked(
                self.tokenizer.as_ref().expect("tokenizer loaded"),
                &text,
                &start,
                u32::try_from(text.len()).unwrap_or(u32::MAX),
            );
            lines.push((n, tokens));
            self.store.set_end_state(n, end);
            if lines.len() >= self.tuning.batch_lines as usize
                || started.elapsed() >= self.tuning.batch_time
            {
                break;
            }
        }
        self.stats
            .lines_tokenized
            .fetch_add(lines.len() as u64, Ordering::Relaxed);
        let all_valid = self.store.all_valid();
        if all_valid {
            self.reported_valid = Some(self.version);
        }
        self.post_accurate(lines, all_valid);
    }

    fn post_accurate(&mut self, lines: Vec<(u32, LineTokens)>, all_valid: bool) {
        self.seq += 1;
        let runs = runs_of(&lines);
        self.log.push((self.seq, runs));
        self.post(Batch {
            version: self.version,
            seq: self.seq,
            heuristic: false,
            lines,
            all_valid,
        });
    }

    fn post(&mut self, batch: Batch) {
        if self.tx.send(batch).is_err() {
            self.closed = true;
            return;
        }
        (self.waker)();
    }

    // --- viewport pass ---

    /// The invalid lines in the viewport, as runs, when the viewport lies past the first
    /// invalid line (`tokenizeHeuristically`'s condition). Otherwise the forward pass will
    /// reach the viewport, or has passed it, and nothing is needed.
    fn heuristic_runs(&self) -> Vec<Range<u32>> {
        let Some(first) = self.store.first_invalid() else {
            return Vec::new();
        };
        let lines = self.snapshot.line_count();
        let (vs, ve) = (self.viewport.start, self.viewport.end.min(lines));
        if vs >= ve || first >= vs {
            return Vec::new();
        }
        self.store
            .invalid()
            .ranges()
            .iter()
            .filter_map(|&(a, b)| {
                let (lo, hi) = (a.max(vs), b.min(ve));
                (lo < hi).then_some(lo..hi)
            })
            .collect()
    }

    fn post_heuristic(&mut self, runs: &[Range<u32>]) {
        let initial = self
            .tokenizer
            .as_ref()
            .expect("tokenizer loaded")
            .initial_state();
        let mut lines: Vec<(u32, LineTokens)> = Vec::new();
        for run in runs {
            let mut state = self.guess_start_state(run.start, &initial);
            for n in run.clone() {
                let text = self.snapshot.line(n);
                let (tokens, end) = tokenize_checked(
                    self.tokenizer.as_ref().expect("tokenizer loaded"),
                    &text,
                    &state,
                    u32::try_from(text.len()).unwrap_or(u32::MAX),
                );
                lines.push((n, tokens));
                state = end;
            }
        }
        self.stats
            .heuristic_lines
            .fetch_add(lines.len() as u64, Ordering::Relaxed);
        self.post(Batch {
            version: self.version,
            seq: 0,
            heuristic: true,
            lines,
            all_valid: false,
        });
    }

    /// `guessStartState`: tokenize the less-indented lines above `line` to get a likely state.
    fn guess_start_state(&self, line: u32, initial: &Arc<StateStack>) -> Arc<StateStack> {
        let (relevant, start) =
            find_likely_relevant_lines(&self.snapshot, line, &self.store, initial);
        let mut state = start.unwrap_or_else(|| initial.clone());
        let tokenizer = self.tokenizer.as_ref().expect("tokenizer loaded");
        for text in relevant {
            let (_, end) = tokenize_checked(
                tokenizer,
                &text,
                &state,
                u32::try_from(text.len()).unwrap_or(u32::MAX),
            );
            state = end;
        }
        state
    }
}

/// `getLineFirstNonWhitespaceColumn`: 1-based column of the first character that is not a
/// space or tab, or 0 if the line has none.
fn first_non_whitespace_column(text: &str) -> usize {
    text.bytes()
        .position(|b| b != b' ' && b != b'\t')
        .map_or(0, |i| i + 1)
}

/// `findLikelyRelevantLines`: walking up from `line`, the lines that are indented less than
/// every line between them and `line`, oldest first, and the stored start state of the
/// nearest such line, if there is one.
pub(super) fn find_likely_relevant_lines(
    buf: &TextBuffer,
    line: u32,
    store: &StateStore,
    initial: &Arc<StateStack>,
) -> (Vec<String>, Option<Arc<StateStack>>) {
    let mut non_ws = first_non_whitespace_column(&buf.line(line));
    let mut relevant: Vec<String> = Vec::new();
    let mut start_state: Option<Arc<StateStack>> = None;
    let mut i = i64::from(line) - 1;
    while non_ws > 1 && i >= 0 {
        let n = u32::try_from(i).unwrap_or(0);
        let text = buf.line(n);
        let col = first_non_whitespace_column(&text);
        i -= 1;
        // Ignore lines full of whitespace.
        if col == 0 {
            continue;
        }
        if col < non_ws {
            relevant.push(text.into_owned());
            non_ws = col;
            start_state = store.start_state(n, initial);
            if start_state.is_some() {
                break;
            }
        }
    }
    relevant.reverse();
    (relevant, start_state)
}

/// Maximal runs of consecutive line numbers.
fn runs_of(lines: &[(u32, LineTokens)]) -> Vec<Range<u32>> {
    let mut runs: Vec<Range<u32>> = Vec::new();
    for &(n, _) in lines {
        match runs.last_mut() {
            Some(r) if r.end == n => r.end = n + 1,
            _ => runs.push(n..n + 1),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Registry;

    #[test]
    #[should_panic(expected = "never on the UI thread")]
    fn tokenizing_outside_a_worker_scope_panics() {
        let registry = Registry::builtin();
        let grammar = registry.grammar_for_language("typescript").unwrap();
        let tokenizer = LineTokenizer::new(grammar);
        let _ = tokenize_checked(&tokenizer, "let a;", &tokenizer.initial_state(), 6);
    }

    #[test]
    fn inside_a_worker_scope_tokenizing_works() {
        let registry = Registry::builtin();
        let grammar = registry.grammar_for_language("typescript").unwrap();
        let tokenizer = LineTokenizer::new(grammar);
        let _scope = WorkerScope::enter();
        let (tokens, _) = tokenize_checked(&tokenizer, "let a;", &tokenizer.initial_state(), 6);
        assert!(tokens.len() > 2);
    }

    #[test]
    fn relevant_lines_are_the_less_indented_ones_above() {
        use nuce_text::Eol;
        let buf = TextBuffer::from_text(
            "function f() {\n    if (x) {\n\n        a;\n        b;\n    }\n}\n",
            Eol::Lf,
        );
        let store = StateStore::new(buf.line_count());
        let initial = StateStack::initial();
        let (lines, state) = find_likely_relevant_lines(&buf, 4, &store, &initial);
        assert_eq!(lines, ["function f() {", "    if (x) {"]);
        // line 0's start state is the initial state, so the walk stops there
        assert!(state.is_some());
    }
}
