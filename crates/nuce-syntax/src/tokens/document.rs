// Ported from VS Code `src/vs/editor/common/tokens/contiguousTokensStore.ts` and the version
// handling of `src/vs/workbench/services/textMate/browser/backgroundTokenization/` (MIT,
// Copyright (c) Microsoft Corporation), at tag 1.149.0.

//! [`TokenizedDocument`]: the UI-side handle to a document's tokens and its worker.

use std::ops::Range as LineRange;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use nuce_text::{Range, TextBuffer};

use super::store::TokenStore;
use super::worker::{Batch, LineChange, Stats, ToWorker, TokenizerTuning, WorkerCore};
use super::{RegistryHandle, Waker, WorkerMode, is_too_large_for_tokenization};
use crate::languages::LanguageId;

/// The worker core and its inbox, in [`WorkerMode::Manual`].
struct ManualWorker {
    core: WorkerCore,
    rx: Receiver<ToWorker>,
}

/// A document's tokens. See the [module docs](super).
pub struct TokenizedDocument {
    store: TokenStore,
    /// Counts edit batches; tags the worker's snapshots and results.
    version: u64,
    to_worker: Sender<ToWorker>,
    from_worker: Receiver<Batch>,
    manual: Option<ManualWorker>,
    /// The highest accurate batch sequence applied.
    acked_seq: u64,
    /// The version for which the worker reported that no line is invalid.
    valid_version: Option<u64>,
    viewport: LineRange<u32>,
    last_result_version: Option<u64>,
    stats: Arc<Stats>,
}

impl TokenizedDocument {
    /// Starts tokenizing `buffer` as `language` with the default tuning. See
    /// [`Self::open_with`].
    #[must_use]
    pub fn open(
        registry: impl Into<RegistryHandle>,
        language: &LanguageId,
        buffer: &TextBuffer,
        waker: Waker,
        mode: WorkerMode,
    ) -> Option<Self> {
        Self::open_with(
            registry,
            language,
            buffer,
            waker,
            mode,
            TokenizerTuning::default(),
        )
    }

    /// Starts tokenizing `buffer` as `language`. Returns `None` if the language has no grammar
    /// or the document is too large (over 20 MB of UTF-16 or 300,000 lines, decided here and
    /// never changed). In thread mode this starts the worker, which loads the grammar itself;
    /// the UI thread parses no grammar.
    #[must_use]
    pub fn open_with(
        registry: impl Into<RegistryHandle>,
        language: &LanguageId,
        buffer: &TextBuffer,
        waker: Waker,
        mode: WorkerMode,
        tuning: TokenizerTuning,
    ) -> Option<Self> {
        let registry = registry.into();
        registry.get().scope_for_language(language.as_str())?;
        if is_too_large_for_tokenization(buffer) {
            return None;
        }

        let (to_worker, worker_rx) = channel();
        let (batch_tx, from_worker) = channel();
        let stats = Arc::new(Stats::default());
        let core = WorkerCore::new(
            registry,
            language.clone(),
            buffer.clone(),
            tuning,
            stats.clone(),
            batch_tx,
            waker,
        );
        let manual = match mode {
            WorkerMode::Manual => Some(ManualWorker {
                core,
                rx: worker_rx,
            }),
            WorkerMode::Thread => {
                std::thread::Builder::new()
                    .name("nuce-tokenizer".into())
                    .spawn(move || run_thread(core, &worker_rx))
                    .ok()?;
                #[cfg(feature = "counters")]
                crate::counters::record_worker_thread();
                None
            }
        };
        Some(Self {
            store: TokenStore::new(buffer.line_count()),
            version: 0,
            to_worker,
            from_worker,
            manual,
            acked_seq: 0,
            valid_version: None,
            viewport: 0..0,
            last_result_version: None,
            stats,
        })
    }

    /// The document changed: `edits` are the ranges that were replaced and their new text, in
    /// coordinates before the edit (the list that was passed to `TextBuffer::apply_edits`),
    /// and `buffer` is the text after them.
    ///
    /// Rebases the stored tokens in time proportional to the edited lines
    /// (`ContiguousTokensStore.acceptEdit`): tokens on unchanged text keep their metadata and
    /// inserted text takes the metadata of the token it lands in, so edited lines keep their
    /// colors until the worker retokenizes them. Sends the new snapshot to the worker, which
    /// starts at the first edited line. Bumps the version.
    pub fn accept_edit(&mut self, buffer: &TextBuffer, edits: &[(Range, String)]) {
        // Results of the current version that are already waiting count as applied.
        self.poll();

        let mut items: Vec<(Range, &str)> = edits
            .iter()
            .map(|(r, t)| (Range::ordered(r.start, r.end), t.as_str()))
            .collect();
        // Last to first: each edit's coordinates are then unaffected by the others.
        items.sort_by_key(|(r, _)| std::cmp::Reverse((r.start, r.end)));
        let mut changes = Vec::with_capacity(items.len());
        for (range, text) in items {
            let (eol_count, first_line_len) = measure(text);
            self.store.accept_edit(range, eol_count, first_line_len);
            changes.push(LineChange {
                start: range.start.line,
                old_len: range.end.line - range.start.line + 1,
                new_len: eol_count + 1,
            });
        }
        if self.store.len() != buffer.line_count() {
            // The edits do not add up to the new text (the worker notices the same).
            self.store.resize(buffer.line_count());
        }
        self.version += 1;
        // A send fails only when the worker is gone; there is then nothing to tell.
        let _ = self.to_worker.send(ToWorker::Edit {
            version: self.version,
            snapshot: buffer.clone(),
            changes,
            acked_seq: self.acked_seq,
        });
    }

    /// Tells the worker which lines are visible. Past the first invalid line the worker
    /// tokenizes them first, from a guessed start state.
    pub fn set_viewport(&mut self, range: LineRange<u32>) {
        if range == self.viewport {
            return;
        }
        self.viewport = range.clone();
        let _ = self.to_worker.send(ToWorker::Viewport(range));
    }

    /// Applies the worker's results of the current version and drops the rest. Returns whether
    /// any tokens, or the fully-tokenized state, changed. Never blocks and never tokenizes.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.from_worker.try_recv() {
                Ok(batch) => changed |= self.apply(batch),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return changed,
            }
        }
    }

    fn apply(&mut self, batch: Batch) -> bool {
        self.last_result_version = Some(batch.version);
        if batch.version != self.version {
            // Computed for an older text; the worker has been told about the newer one.
            return false;
        }
        let mut changed = false;
        for (n, tokens) in batch.lines {
            changed |= self.store.set(n, tokens, batch.heuristic);
        }
        if !batch.heuristic {
            self.acked_seq = self.acked_seq.max(batch.seq);
            let was_valid = self.is_fully_tokenized();
            self.valid_version = batch.all_valid.then_some(batch.version);
            changed |= was_valid != self.is_fully_tokenized();
        }
        changed
    }

    /// `(start byte, metadata)` pairs of `line`, and whether they come from the heuristic pass.
    /// Empty when the line has no tokens: draw it in the editor foreground.
    #[must_use]
    pub fn line_tokens(&self, line: u32) -> (&[u32], bool) {
        self.store.get(line)
    }

    /// Whether `line` has tokens of any kind (an empty line that was tokenized counts).
    #[must_use]
    pub fn has_tokens(&self, line: u32) -> bool {
        self.store.has_tokens(line)
    }

    /// True when the worker has tokenized every line of the current version.
    #[must_use]
    pub fn is_fully_tokenized(&self) -> bool {
        self.valid_version == Some(self.version)
    }

    /// In [`WorkerMode::Manual`]: handles the pending messages, then runs one unit of work
    /// (the heuristic pass for the viewport, one forward batch, or the all-valid report) on
    /// this thread, and posts the result as the worker thread would. Returns false when there
    /// was nothing to do, and always in thread mode.
    pub fn run_worker_step(&mut self) -> bool {
        let Some(m) = self.manual.as_mut() else {
            return false;
        };
        while let Ok(msg) = m.rx.try_recv() {
            m.core.handle(msg);
        }
        m.core.step()
    }

    /// The document version: the number of edit batches accepted.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The version of the last result received, whether it was applied or dropped.
    #[must_use]
    pub fn last_result_version(&self) -> Option<u64> {
        self.last_result_version
    }

    /// Lines tokenized by the forward pass so far.
    #[must_use]
    pub fn lines_tokenized(&self) -> u64 {
        self.stats.lines_tokenized.load(Ordering::Relaxed)
    }

    /// Lines tokenized by the heuristic pass so far.
    #[must_use]
    pub fn heuristic_lines_tokenized(&self) -> u64 {
        self.stats.heuristic_lines.load(Ordering::Relaxed)
    }

    /// Heap bytes held by the token store.
    #[must_use]
    pub fn token_heap_bytes(&self) -> usize {
        self.store.heap_bytes()
    }
}

impl Drop for TokenizedDocument {
    fn drop(&mut self) {
        // The worker sees the closed channel and ends. Freeing many lines of tokens takes a
        // while: do it off the UI thread.
        let store = std::mem::replace(&mut self.store, TokenStore::new(0));
        if store.len() > 10_000 {
            let _ = std::thread::Builder::new()
                .name("nuce-drop".into())
                .spawn(move || drop(store));
        }
    }
}

/// The number of line breaks (`\r\n`, `\r` and `\n` each count once) in `text`, and the byte
/// length of its first line.
fn measure(text: &str) -> (u32, u32) {
    let b = text.as_bytes();
    let first = b
        .iter()
        .position(|&c| c == b'\n' || c == b'\r')
        .unwrap_or(b.len());
    let mut eols = 0u32;
    let mut i = first;
    while i < b.len() {
        match b[i] {
            b'\r' => {
                eols += 1;
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            b'\n' => eols += 1,
            _ => {}
        }
        i += 1;
    }
    (eols, u32::try_from(first).unwrap_or(u32::MAX))
}

/// The worker thread: handle messages, work when there is work, sleep when there is not.
fn run_thread(mut core: WorkerCore, rx: &Receiver<ToWorker>) {
    loop {
        let msg = if core.has_work() {
            match rx.try_recv() {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return,
            }
        };
        if let Some(m) = msg {
            core.handle(m);
        } else {
            core.step();
            if core.is_closed() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_counts_breaks_and_the_first_line() {
        assert_eq!(measure(""), (0, 0));
        assert_eq!(measure("abc"), (0, 3));
        assert_eq!(measure("ab\ncd\r\nef\rg"), (3, 2));
        assert_eq!(measure("\n"), (1, 0));
    }
}
