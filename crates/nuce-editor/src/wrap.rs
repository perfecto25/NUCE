//! Word wrap: the [`WrappedViewModel`] that plugs wrapping into the [`ViewModel`] trait, on top
//! of the blocked [`WrapMap`] (see `wrap_map.rs`).
//!
//! Small documents (at most [`WrapTuning::large_threshold`] lines and [`WrapTuning::large_bytes`]
//! bytes) are wrapped synchronously. Large documents wrap the visible range plus a margin on the
//! UI thread and the rest on workers, in chunks, on an O(1) clone of the rope; the UI applies
//! chunks in small resumable slices with edit rebasing and keeps the first visible model line
//! fixed (see [`WrappedViewModel::prepare_frame`]). Lines that are not computed yet count as one
//! view line.
//!
//! Wrapping column per `editor.wordWrap`: `on` wraps at the layout's `viewportColumn`,
//! `wordWrapColumn` at `editor.wordWrapColumn`, `bounded` at the smaller of the two (VS Code
//! `EditorLayoutInfoComputer.computeLayout`).

use crate::breaks::{BreakClassifier, LineBreaks, create_line_breaks};
use crate::options::{WordWrap, WrappingIndent};
use crate::view_model::{Affinity, ViewModel, ViewPosition};
pub use crate::wrap_map::WrapMap;
use nuce_text::{Position, TextBuffer};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// A callback that wakes the UI loop (worker threads call it after posting a chunk).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Everything that determines the wrapping column and how lines break.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrapConfig {
    pub mode: WordWrap,
    pub word_wrap_column: u32,
    /// `LayoutInfo::viewport_column`.
    pub viewport_column: u32,
    pub tab_size: u32,
    pub indent: WrappingIndent,
}

impl WrapConfig {
    /// The wrapping column in visible columns, or `None` when wrapping is off.
    #[must_use]
    pub fn wrapping_column(&self) -> Option<u32> {
        let viewport = self.viewport_column.max(1);
        let column = self.word_wrap_column.max(1);
        match self.mode {
            WordWrap::Off => None,
            WordWrap::On => Some(viewport),
            WordWrap::WordWrapColumn => Some(column),
            WordWrap::Bounded => Some(viewport.min(column)),
        }
    }
}

/// `editor.action.toggleWordWrap`: `off` becomes `on`, anything else becomes `off`.
#[must_use]
pub fn toggled(mode: WordWrap) -> WordWrap {
    if mode == WordWrap::Off {
        WordWrap::On
    } else {
        WordWrap::Off
    }
}

/// How the large-document worker runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerMode {
    /// A real background thread per job.
    Thread,
    /// No thread: [`WrappedViewModel::run_worker_step`] computes the next chunk on the caller's
    /// thread (deterministic tests).
    Manual,
}

/// Tunables; the defaults are the design's numbers.
#[derive(Clone, Copy, Debug)]
pub struct WrapTuning {
    /// Documents with more lines than this use the worker (20,000).
    pub large_threshold: u32,
    /// Documents with more bytes than this use the worker, whatever their line count (8 MB).
    pub large_bytes: usize,
    /// Lines per worker chunk (65,536).
    pub chunk_lines: u32,
    /// Lines wrapped synchronously either side of the viewport (100).
    pub sync_margin: u32,
    /// Time the UI spends applying chunks in one call. Application is resumable, so a chunk
    /// may be applied over several calls; every call makes some progress.
    pub apply_budget: Duration,
    /// Time an edit on a large document spends wrapping its new lines synchronously; the rest
    /// are placeholders that a worker fills in.
    pub edit_budget: Duration,
    pub worker: WorkerMode,
}

impl Default for WrapTuning {
    fn default() -> Self {
        Self {
            large_threshold: 20_000,
            large_bytes: 8 * 1024 * 1024,
            chunk_lines: 65_536,
            sync_margin: 100,
            apply_budget: Duration::from_millis(4),
            edit_budget: Duration::from_millis(4),
            worker: WorkerMode::Thread,
        }
    }
}

/// How many lines the chunk applier processes between clock checks.
const APPLY_CHECK_EVERY: u32 = 1024;

/// A change to the model lines: `old_line_count` lines starting at `start_line` (before the
/// change) became `new_line_count` lines (after it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineChange {
    pub start_line: u32,
    pub old_line_count: u32,
    pub new_line_count: u32,
}

// ---------------------------------------------------------------------------------------------
// Worker

/// Drops a value on a throwaway thread (large maps and queued chunks take long to free).
fn discard<T: Send + 'static>(value: T) {
    // If the spawn fails the closure, and the value, is dropped right here.
    let _ = std::thread::Builder::new()
        .name("nuce-wrap-drop".into())
        .spawn(move || drop(value));
}

fn wrap_text(
    classifier: &BreakClassifier,
    text: &str,
    tab: u32,
    column: u32,
    indent: WrappingIndent,
) -> (u32, Option<LineBreaks>) {
    match create_line_breaks(classifier, text, tab, column, indent) {
        Some(b) => (b.view_line_count(), Some(b)),
        None => (1, None),
    }
}

#[derive(Clone)]
struct ChunkParams {
    classifier: Arc<BreakClassifier>,
    tab: u32,
    column: u32,
    indent: WrappingIndent,
}

/// The wrapping of snapshot lines `first..first + counts.len()`.
struct ChunkResult {
    /// Edit-batch counter when the snapshot was taken.
    version: u64,
    first: u32,
    counts: Vec<u32>,
    /// `(index within the chunk, breaks)` for lines that wrap, ascending. Taken (moved out) as
    /// the chunk is applied.
    wrapped: Vec<(u32, LineBreaks)>,
}

/// Wraps `count` lines of `buf` starting at `first`. Used by the worker thread and by tests.
fn compute_chunk(
    buf: &TextBuffer,
    p: &ChunkParams,
    first: u32,
    count: u32,
    version: u64,
) -> ChunkResult {
    let mut counts = Vec::with_capacity(count as usize);
    let mut wrapped = Vec::new();
    for k in 0..count {
        let text = buf.line(first + k);
        let (c, b) = wrap_text(&p.classifier, &text, p.tab, p.column, p.indent);
        counts.push(c);
        if let Some(b) = b {
            wrapped.push((k, b));
        }
    }
    ChunkResult {
        version,
        first,
        counts,
        wrapped,
    }
}

/// A run of snapshot lines that is still intact in the current document.
#[derive(Clone, Copy, Debug)]
struct Piece {
    snap_start: u32,
    cur_start: u32,
    len: u32,
}

struct Manual {
    snapshot: TextBuffer,
    tx: Sender<ChunkResult>,
    next_chunk: u32,
}

/// A chunk being applied, possibly over several calls.
struct Pending {
    chunk: ChunkResult,
    /// Next chunk-relative line to apply.
    next: u32,
    /// Cursor into `chunk.wrapped`.
    wi: usize,
}

/// A wrapping job: wraps model lines `range_start..range_start + range_len` of a snapshot.
struct Job {
    params: ChunkParams,
    range_start: u32,
    range_len: u32,
    chunk_lines: u32,
    total_chunks: u32,
    applied_chunks: u32,
    version: u64,
    rx: Receiver<ChunkResult>,
    cancel: Arc<AtomicBool>,
    /// Snapshot lines still intact, with their current positions. Lines touched by an edit are
    /// absent: the edit already wrapped them (or started its own job for them).
    pieces: Vec<Piece>,
    pending: Option<Pending>,
    manual: Option<Manual>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Job {
    /// Records that `old` lines at `start` became `new` lines.
    fn rebase(&mut self, start: u32, old: u32, new: u32) {
        let old_end = start + old;
        let new_end = start + new;
        let mut out = Vec::with_capacity(self.pieces.len() + 1);
        for p in &self.pieces {
            let end = p.cur_start + p.len;
            if end <= start {
                out.push(*p);
            } else if p.cur_start >= old_end {
                out.push(Piece {
                    cur_start: p.cur_start - old + new,
                    ..*p
                });
            } else {
                if p.cur_start < start {
                    out.push(Piece {
                        len: start - p.cur_start,
                        ..*p
                    });
                }
                if end > old_end {
                    let cut = old_end - p.cur_start;
                    out.push(Piece {
                        snap_start: p.snap_start + cut,
                        cur_start: new_end,
                        len: end - old_end,
                    });
                }
            }
        }
        self.pieces = out;
    }
}

// ---------------------------------------------------------------------------------------------
// Scroll anchor

/// A scroll position expressed as "this model line, this segment, this many pixels in", which
/// survives changes to the view-line counts above it.
#[derive(Clone, Copy, Debug)]
struct Anchor {
    model_line: u32,
    segment: u32,
    frac: f64,
}

/// What [`WrappedViewModel::prepare_frame`] tells the caller.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameUpdate {
    /// The scroll top to use: the first visible model line is unchanged by wrapping updates.
    pub scroll_top: f64,
    /// Chunks may still be queued (the apply budget ran out): request another frame.
    pub more_pending: bool,
}

// ---------------------------------------------------------------------------------------------
// WrappedViewModel

/// The wrapping view model: with wrapping off it behaves like the identity model.
pub struct WrappedViewModel {
    cfg: WrapConfig,
    column: Option<u32>,
    map: Option<WrapMap>,
    classifier: Arc<BreakClassifier>,
    tuning: WrapTuning,
    waker: Waker,
    /// Counts edit batches; tags worker snapshots.
    version: u64,
    /// Model lines known to be wrapped synchronously while wrapping is incomplete.
    synced: Range<u32>,
    jobs: Vec<Job>,
    /// A worker died (spawn failure, panic) before finishing: only the visible range is wrapped
    /// (by `prepare_frame`) until the next rebuild.
    degraded: bool,
}

impl WrappedViewModel {
    /// Builds the view model for `buf`. Small documents are wrapped before this returns; for a
    /// large one the visible range is wrapped by the first [`Self::prepare_frame`].
    #[must_use]
    pub fn new(buf: &TextBuffer, cfg: WrapConfig, tuning: WrapTuning, waker: Waker) -> Self {
        let mut vm = Self {
            cfg,
            column: cfg.wrapping_column(),
            map: None,
            classifier: Arc::new(BreakClassifier::default()),
            tuning,
            waker,
            version: 0,
            synced: 0..0,
            jobs: Vec::new(),
            degraded: false,
        };
        vm.rebuild(buf);
        vm
    }

    #[must_use]
    pub fn config(&self) -> &WrapConfig {
        &self.cfg
    }

    /// The current wrapping column; `None` when wrapping is off.
    #[must_use]
    pub fn wrapping_column(&self) -> Option<u32> {
        self.column
    }

    /// True when every line is wrapped (no worker running, none failed).
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.jobs.is_empty() && !self.degraded
    }

    /// Edit batches seen so far (the tag of worker snapshots).
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The map (None when wrapping is off).
    #[must_use]
    pub fn map(&self) -> Option<&WrapMap> {
        self.map.as_ref()
    }

    fn is_large(&self, buf: &TextBuffer) -> bool {
        buf.line_count() > self.tuning.large_threshold || buf.len_bytes() > self.tuning.large_bytes
    }

    fn params(&self, column: u32) -> ChunkParams {
        ChunkParams {
            classifier: Arc::clone(&self.classifier),
            tab: self.cfg.tab_size,
            column,
            indent: self.cfg.indent,
        }
    }

    fn wrap_line(&self, text: &str, column: u32) -> (u32, Option<LineBreaks>) {
        wrap_text(
            &self.classifier,
            text,
            self.cfg.tab_size,
            column,
            self.cfg.indent,
        )
    }

    /// Cancels all jobs and frees them, and the map, off the UI thread.
    fn drop_state(&mut self) {
        let jobs = std::mem::take(&mut self.jobs);
        for j in &jobs {
            j.cancel.store(true, Ordering::Relaxed);
        }
        if !jobs.is_empty() {
            discard(jobs);
        }
        if let Some(map) = self.map.take()
            && map.block_count() > 2
        {
            discard(map);
        }
        self.synced = 0..0;
        self.degraded = false;
    }

    /// Wraps everything from scratch: all lines for a small document, or an unwrapped map plus a
    /// worker for a large one.
    fn rebuild(&mut self, buf: &TextBuffer) {
        self.drop_state();
        let Some(column) = self.column else {
            return;
        };
        let n = buf.line_count();
        if self.is_large(buf) {
            self.map = Some(WrapMap::unwrapped(n));
            self.start_job(buf, column, 0, n);
        } else {
            let mut counts = Vec::with_capacity(n as usize);
            let mut breaks = Vec::new();
            for l in 0..n {
                let (c, b) = self.wrap_line(&buf.line(l), column);
                counts.push(c);
                if let Some(b) = b {
                    breaks.push((l, b));
                }
            }
            self.map = Some(WrapMap::from_parts(&counts, breaks));
        }
    }

    /// Starts a job for model lines `range_start..range_start + range_len` of `buf`.
    fn start_job(&mut self, buf: &TextBuffer, column: u32, range_start: u32, range_len: u32) {
        if range_len == 0 {
            return;
        }
        let chunk = self.tuning.chunk_lines.max(1);
        let total_chunks = range_len.div_ceil(chunk);
        let params = self.params(column);
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let snapshot = buf.clone();
        let version = self.version;
        let mut spawn_failed = false;
        let manual = match self.tuning.worker {
            WorkerMode::Manual => Some(Manual {
                snapshot,
                tx,
                next_chunk: 0,
            }),
            WorkerMode::Thread => {
                let p = params.clone();
                let c = Arc::clone(&cancel);
                let waker = Arc::clone(&self.waker);
                let spawned =
                    std::thread::Builder::new()
                        .name("nuce-wrap".into())
                        .spawn(move || {
                            for k in 0..total_chunks {
                                if c.load(Ordering::Relaxed) {
                                    return;
                                }
                                let off = k * chunk;
                                let count = chunk.min(range_len - off);
                                let r =
                                    compute_chunk(&snapshot, &p, range_start + off, count, version);
                                if tx.send(r).is_err() {
                                    return;
                                }
                                waker();
                            }
                        });
                spawn_failed = spawned.is_err();
                None
            }
        };
        if spawn_failed {
            // `tx` died with the failed closure: the job below reports Disconnected on the
            // next apply and the model degrades to visible-range wrapping.
            self.degraded = true;
        }
        self.jobs.push(Job {
            params,
            range_start,
            range_len,
            chunk_lines: chunk,
            total_chunks,
            applied_chunks: 0,
            version,
            rx,
            cancel,
            pieces: vec![Piece {
                snap_start: range_start,
                cur_start: range_start,
                len: range_len,
            }],
            pending: None,
            manual,
        });
    }

    /// In [`WorkerMode::Manual`]: computes the next chunk of the first job that has one left, on
    /// this thread, and queues it as the worker thread would. Returns false when there is
    /// nothing left to compute.
    pub fn run_worker_step(&mut self) -> bool {
        let mut stepped = false;
        for job in &mut self.jobs {
            let Some(m) = job.manual.as_mut() else {
                continue;
            };
            if m.next_chunk >= job.total_chunks {
                continue;
            }
            let off = m.next_chunk * job.chunk_lines;
            let count = job.chunk_lines.min(job.range_len - off);
            let r = compute_chunk(
                &m.snapshot,
                &job.params,
                job.range_start + off,
                count,
                job.version,
            );
            m.next_chunk += 1;
            let _ = m.tx.send(r);
            stepped = true;
            break;
        }
        if stepped {
            (self.waker)();
        }
        stepped
    }

    /// Test hook: kills every manual worker as a panicked thread would (its channel closes).
    #[cfg(test)]
    fn kill_workers(&mut self) {
        for job in &mut self.jobs {
            job.manual = None;
        }
    }

    // --- applying worker results ---

    /// Applies queued chunks within the budget. Returns true when the budget ran out (more may
    /// be queued).
    fn apply_chunks(&mut self) -> bool {
        if self.jobs.is_empty() {
            return false;
        }
        let deadline = Instant::now() + self.tuning.apply_budget;
        let mut more = false;
        let jobs = std::mem::take(&mut self.jobs);
        let mut keep = Vec::with_capacity(jobs.len());
        for (index, mut job) in jobs.into_iter().enumerate() {
            // The deadline bounds the whole call, not just one job; the first job always gets a
            // turn so every call makes progress.
            if index > 0 && Instant::now() >= deadline {
                more = true;
                keep.push(job);
                continue;
            }
            let mut finished = false;
            let mut dead = false;
            loop {
                if job.pending.is_none() {
                    match job.rx.try_recv() {
                        Ok(chunk) => {
                            job.pending = Some(Pending {
                                chunk,
                                next: 0,
                                wi: 0,
                            });
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            dead = true;
                            break;
                        }
                    }
                }
                if !self.apply_pending(&mut job, deadline) {
                    more = true;
                    break;
                }
                job.pending = None;
                job.applied_chunks += 1;
                if job.applied_chunks >= job.total_chunks {
                    finished = true;
                    break;
                }
                if Instant::now() >= deadline {
                    more = true;
                    break;
                }
            }
            if dead && !finished {
                self.degraded = true;
                discard(job);
            } else if !finished {
                keep.push(job);
            }
        }
        // Edits during the loop are impossible (single thread), so `self.jobs` is still empty.
        self.jobs = keep;
        more
    }

    /// Applies the job's pending chunk until it is done or the deadline passes (checked every
    /// [`APPLY_CHECK_EVERY`] lines; at least that many lines are applied per call). Returns
    /// true when the chunk is finished.
    fn apply_pending(&mut self, job: &mut Job, deadline: Instant) -> bool {
        let Some(map) = self.map.as_mut() else {
            return true;
        };
        let Some(p) = job.pending.as_mut() else {
            return true;
        };
        let first = p.chunk.first;
        let len = u32::try_from(p.chunk.counts.len()).unwrap_or(u32::MAX);
        let current_lines = map.line_count();
        let mut since_check = 0u32;
        let mut pi = job
            .pieces
            .partition_point(|pc| pc.snap_start + pc.len <= first + p.next);
        while p.next < len {
            let s = first + p.next;
            while pi < job.pieces.len() && job.pieces[pi].snap_start + job.pieces[pi].len <= s {
                pi += 1;
            }
            let Some(pc) = job.pieces.get(pi) else {
                p.next = len;
                break;
            };
            if s < pc.snap_start {
                p.next = pc.snap_start - first;
                continue;
            }
            let cur = pc.cur_start + (s - pc.snap_start);
            let idx = p.next;
            p.next += 1;
            if cur < current_lines {
                let count = p.chunk.counts[idx as usize];
                if map.count(cur) != count {
                    while p.wi < p.chunk.wrapped.len() && p.chunk.wrapped[p.wi].0 < idx {
                        p.wi += 1;
                    }
                    let br = match p.chunk.wrapped.get_mut(p.wi) {
                        Some((i, b)) if *i == idx => Some(std::mem::replace(
                            b,
                            LineBreaks {
                                offsets: Vec::new(),
                                indent: 0,
                            },
                        )),
                        _ => None,
                    };
                    map.set(cur, count, br);
                }
            }
            since_check += 1;
            if since_check >= APPLY_CHECK_EVERY {
                since_check = 0;
                if Instant::now() >= deadline {
                    return p.next >= len;
                }
            }
        }
        debug_assert!(p.chunk.version <= self.version);
        true
    }

    /// Wraps the model lines `first..last_exclusive` that are not yet known to be wrapped.
    fn sync_range(&mut self, buf: &TextBuffer, first: u32, last_exclusive: u32) {
        let Some(column) = self.column else { return };
        if self.is_complete() {
            return;
        }
        let n = buf
            .line_count()
            .min(self.map.as_ref().map_or(0, WrapMap::line_count));
        let first = first.min(n);
        let last = last_exclusive.min(n);
        if first >= last {
            return;
        }
        let s = self.synced.clone();
        let mut todo: Vec<Range<u32>> = Vec::new();
        let new_synced = if s.is_empty() || last <= s.start || first >= s.end {
            todo.push(first..last);
            first..last
        } else {
            if first < s.start {
                todo.push(first..s.start);
            }
            if last > s.end {
                todo.push(s.end..last);
            }
            first.min(s.start)..last.max(s.end)
        };
        for r in todo {
            for l in r {
                let (c, b) = self.wrap_line(&buf.line(l), column);
                if let Some(map) = self.map.as_mut()
                    && (c != map.count(l) || (c > 1 && map.breaks(l) != b.as_ref()))
                {
                    map.set(l, c, b);
                }
            }
        }
        self.synced = new_synced;
    }

    // --- anchors ---

    fn view_total(&self, buf: &TextBuffer) -> u32 {
        self.view_line_count(buf)
    }

    fn capture_anchor(
        &self,
        buf: &TextBuffer,
        scroll_top: f64,
        line_height: f64,
    ) -> Option<Anchor> {
        if line_height <= 0.0 || scroll_top < 0.0 {
            return None;
        }
        let vl = (scroll_top / line_height).floor();
        if vl >= f64::from(self.view_total(buf)) {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let vl_u = vl as u32;
        let (model_line, segment) = match &self.map {
            Some(m) => m.locate(vl_u),
            None => (vl_u, 0),
        };
        Some(Anchor {
            model_line,
            segment,
            frac: scroll_top - vl * line_height,
        })
    }

    fn restore_anchor(&self, anchor: Option<Anchor>, scroll_top: f64, line_height: f64) -> f64 {
        let Some(a) = anchor else { return scroll_top };
        let view = match &self.map {
            Some(m) => {
                let line = a.model_line.min(m.line_count().saturating_sub(1));
                m.prefix(line) + a.segment.min(m.count(line) - 1)
            }
            None => a.model_line,
        };
        f64::from(view) * line_height + a.frac
    }

    // --- public operations ---

    /// Call before building a frame. Applies queued worker chunks (resumably, within the
    /// budget), wraps the visible range plus the sync margin while wrapping is incomplete, and
    /// returns the scroll top that keeps the first visible model line where it was.
    pub fn prepare_frame(
        &mut self,
        buf: &TextBuffer,
        scroll_top: f64,
        viewport_height: f64,
        line_height: f64,
    ) -> FrameUpdate {
        if self.map.is_none() || self.is_complete() {
            return FrameUpdate {
                scroll_top,
                more_pending: false,
            };
        }
        let anchor = self.capture_anchor(buf, scroll_top, line_height);
        let more_pending = self.apply_chunks();
        if !self.is_complete() {
            let first_model = anchor.map_or(0, |a| a.model_line);
            let rows = if line_height > 0.0 {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    (viewport_height / line_height).ceil().max(0.0) as u32 + 1
                }
            } else {
                1
            };
            let first_view = self.map.as_ref().map_or(0, |m| {
                let line = first_model.min(m.line_count().saturating_sub(1));
                m.prefix(line) + anchor.map_or(0, |a| a.segment)
            });
            let last_model = self
                .map
                .as_ref()
                .map_or(0, |m| m.locate(first_view + rows).0);
            let margin = self.tuning.sync_margin;
            self.sync_range(
                buf,
                first_model.saturating_sub(margin),
                last_model.saturating_add(margin).saturating_add(1),
            );
        }
        FrameUpdate {
            scroll_top: self.restore_anchor(anchor, scroll_top, line_height),
            more_pending,
        }
    }

    /// Applies new options or a new wrapping column (resize, mode change). Small documents are
    /// re-wrapped synchronously, large ones through the worker. Returns the scroll top that
    /// keeps the first visible model line fixed.
    pub fn set_config(
        &mut self,
        buf: &TextBuffer,
        cfg: WrapConfig,
        scroll_top: f64,
        line_height: f64,
    ) -> f64 {
        let column = cfg.wrapping_column();
        let same = column == self.column
            && cfg.tab_size == self.cfg.tab_size
            && cfg.indent == self.cfg.indent;
        self.cfg = cfg;
        if same {
            return scroll_top;
        }
        let anchor = self.capture_anchor(buf, scroll_top, line_height);
        self.column = column;
        self.rebuild(buf);
        if let Some(a) = anchor {
            // Wrap the neighbourhood of the anchor at once so the next frame is right even if
            // the caller does not call `prepare_frame` first.
            let margin = self.tuning.sync_margin;
            self.sync_range(
                buf,
                a.model_line.saturating_sub(margin),
                a.model_line.saturating_add(margin * 3),
            );
        }
        self.restore_anchor(anchor, scroll_top, line_height)
    }

    /// `editor.action.toggleWordWrap`: `off` becomes `on`, anything else `off`. Returns the new
    /// mode (the caller stores it in the options) and the adjusted scroll top.
    pub fn toggle_word_wrap(
        &mut self,
        buf: &TextBuffer,
        scroll_top: f64,
        line_height: f64,
    ) -> (WordWrap, f64) {
        let mode = toggled(self.cfg.mode);
        let cfg = WrapConfig { mode, ..self.cfg };
        let top = self.set_config(buf, cfg, scroll_top, line_height);
        (mode, top)
    }

    /// Records a change of model lines. `buf` is the text after the change. The changed lines
    /// are wrapped synchronously (on a large document: as many as fit the edit budget, in order;
    /// all of them when the document is small); the others become one-view-line placeholders
    /// that a job on the new range fills in. Other lines keep their wrapping and shift. With
    /// several changes in one transaction, call this in ascending order with each change's start
    /// in the coordinates after the earlier changes, and make sure no two changes touch the same
    /// line.
    pub fn on_edit(&mut self, buf: &TextBuffer, change: LineChange) {
        self.version += 1;
        let Some(column) = self.column else { return };
        let n = buf.line_count();
        let LineChange {
            start_line: start,
            old_line_count: old,
            new_line_count: new,
        } = change;
        let large = self.is_large(buf);
        // More than 10% of the document: all to the worker.
        let all_to_worker = large && new > 1 && u64::from(new) * 10 > u64::from(n);
        let began = Instant::now();
        let mut lines = Vec::with_capacity(new as usize);
        if !all_to_worker {
            for l in 0..new {
                if large && l > 0 && l % 32 == 0 && began.elapsed() >= self.tuning.edit_budget {
                    break;
                }
                lines.push(self.wrap_line(&buf.line(start + l), column));
            }
        }
        let wrapped = u32::try_from(lines.len()).unwrap_or(u32::MAX);
        lines.resize((new) as usize, (1, None));
        if let Some(map) = self.map.as_mut() {
            map.splice(start, old, lines);
        }
        for job in &mut self.jobs {
            job.rebase(start, old, new);
        }
        let s = self.synced.clone();
        if !s.is_empty() {
            if start >= s.end {
                // after the synced range
            } else if start + old <= s.start {
                self.synced = (s.start - old + new)..(s.end - old + new);
            } else {
                self.synced = 0..0;
            }
        }
        if wrapped < new {
            self.start_job(buf, column, start + wrapped, new - wrapped);
        }
    }

    /// Forgets all wrapping and starts over (for edits too complex to describe as changes).
    pub fn reset(&mut self, buf: &TextBuffer) {
        self.version += 1;
        self.rebuild(buf);
    }

    fn slice(text: Cow<'_, str>, span: Range<u32>) -> Cow<'_, str> {
        let (a, b) = (span.start as usize, span.end as usize);
        if a == 0 && b >= text.len() {
            return text;
        }
        match text {
            Cow::Borrowed(s) => Cow::Borrowed(s.get(a..b).unwrap_or("")),
            Cow::Owned(s) => Cow::Owned(s.get(a..b).unwrap_or("").to_string()),
        }
    }
}

impl Drop for WrappedViewModel {
    fn drop(&mut self) {
        // A fully wrapped map takes tens of milliseconds to free: do it off the UI thread.
        self.drop_state();
    }
}

impl ViewModel for WrappedViewModel {
    fn view_line_count(&self, buf: &TextBuffer) -> u32 {
        self.map
            .as_ref()
            .map_or_else(|| buf.line_count(), WrapMap::total)
    }

    fn view_line<'a>(&self, buf: &'a TextBuffer, view_line: u32) -> Cow<'a, str> {
        let (model_line, span) = self.view_line_span(buf, view_line);
        Self::slice(buf.line(model_line), span)
    }

    fn view_line_span(&self, buf: &TextBuffer, view_line: u32) -> (u32, Range<u32>) {
        let Some(map) = &self.map else {
            return (view_line, 0..buf.line_len(view_line));
        };
        let (line, seg) = map.locate(view_line);
        let len = buf.line_len(line);
        match map.breaks(line) {
            None => (line, 0..len),
            Some(b) => {
                let start = if seg == 0 {
                    0
                } else {
                    b.offsets.get(seg as usize - 1).copied().unwrap_or(len)
                };
                let end = b.offsets.get(seg as usize).copied().unwrap_or(len);
                (line, start.min(len)..end.min(len))
            }
        }
    }

    fn model_to_view(&self, buf: &TextBuffer, pos: Position) -> ViewPosition {
        let Some(map) = &self.map else {
            return ViewPosition {
                line: pos.line,
                column: pos.column,
            };
        };
        let pos = buf.validate_position(pos);
        let first = map.prefix(pos.line);
        match map.breaks(pos.line) {
            None => ViewPosition {
                line: first,
                column: pos.column,
            },
            Some(b) => {
                // A position at a break belongs to the start of the following view line.
                let seg = b.offsets.partition_point(|&o| o <= pos.column);
                let start = if seg == 0 { 0 } else { b.offsets[seg - 1] };
                ViewPosition {
                    line: first + u32::try_from(seg).unwrap_or(0),
                    column: pos.column - start,
                }
            }
        }
    }

    fn model_to_view_affinity(
        &self,
        buf: &TextBuffer,
        pos: Position,
        affinity: Affinity,
    ) -> ViewPosition {
        let v = self.model_to_view(buf, pos);
        if affinity == Affinity::Left && v.column == 0 && !self.is_first_segment(buf, v.line) {
            // At a wrap point (column 0 of a continuation): show it at the end of the
            // previous view line instead.
            let (_, prev) = self.view_line_span(buf, v.line - 1);
            return ViewPosition {
                line: v.line - 1,
                column: prev.end - prev.start,
            };
        }
        v
    }

    fn view_to_model(&self, buf: &TextBuffer, pos: ViewPosition) -> Position {
        let Some(map) = &self.map else {
            return buf.validate_position(Position::new(pos.line, pos.column));
        };
        let (line, span) = self.view_line_span(buf, pos.line);
        let _ = map;
        let column = span.start + pos.column.min(span.end - span.start);
        buf.validate_position(Position::new(line, column))
    }

    fn view_line_indent(&self, buf: &TextBuffer, view_line: u32) -> u32 {
        let Some(map) = &self.map else { return 0 };
        let _ = buf;
        let (line, seg) = map.locate(view_line);
        if seg == 0 {
            return 0;
        }
        map.breaks(line).map_or(0, |b| b.indent)
    }
}

// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{CursorContext, Cursors};
    use nuce_text::{Document, Eol, Range as TextRange, Selection};
    use std::sync::atomic::AtomicUsize;

    fn cfg(mode: WordWrap, column: u32, viewport: u32) -> WrapConfig {
        WrapConfig {
            mode,
            word_wrap_column: column,
            viewport_column: viewport,
            tab_size: 4,
            indent: WrappingIndent::Same,
        }
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn row_of(top: f64, lh: f64) -> u32 {
        (top / lh).floor() as u32
    }

    fn no_waker() -> Waker {
        Arc::new(|| {})
    }

    fn small(buf: &TextBuffer, c: WrapConfig) -> WrappedViewModel {
        WrappedViewModel::new(buf, c, WrapTuning::default(), no_waker())
    }

    fn view_lines(vm: &WrappedViewModel, buf: &TextBuffer) -> Vec<String> {
        (0..vm.view_line_count(buf))
            .map(|i| vm.view_line(buf, i).into_owned())
            .collect()
    }

    // --- scenarios ---

    // spec: editor-view/word-wrap
    #[test]
    fn wrap_at_a_space() {
        let buf = TextBuffer::from_text("aaaa bbbb cccc", Eol::Lf);
        let vm = small(&buf, cfg(WordWrap::WordWrapColumn, 10, 100));
        assert_eq!(view_lines(&vm, &buf), ["aaaa bbbb ", "cccc"]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn hard_break_without_break_opportunities() {
        let buf = TextBuffer::from_text("abcdefghij", Eol::Lf);
        let vm = small(&buf, cfg(WordWrap::WordWrapColumn, 4, 100));
        assert_eq!(view_lines(&vm, &buf), ["abcd", "efgh", "ij"]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn wrapping_indent_is_the_same_as_the_line() {
        let buf = TextBuffer::from_text("    aaaa bbbb cccc", Eol::Lf);
        let vm = small(&buf, cfg(WordWrap::WordWrapColumn, 12, 100));
        assert_eq!(vm.view_line_count(&buf), 3);
        assert_eq!(vm.view_line_indent(&buf, 0), 0);
        assert_eq!(vm.view_line_indent(&buf, 1), 4);
        assert_eq!(vm.view_line_indent(&buf, 2), 4);
        // the indent is visual only: the view line text has none added
        assert_eq!(vm.view_line(&buf, 1), "bbbb ");
        // no room for any text after the indent: no indent
        let vm = small(&buf, cfg(WordWrap::WordWrapColumn, 5, 100));
        assert_eq!(vm.view_line_indent(&buf, 1), 0);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn wrap_follows_the_viewport() {
        let text = "x ".repeat(80);
        let buf = TextBuffer::from_text(&text, Eol::Lf);
        let mut vm = small(&buf, cfg(WordWrap::On, 80, 100));
        assert_eq!(vm.wrapping_column(), Some(100));
        assert_eq!(vm.view_line_count(&buf), 2);
        let top = vm.set_config(&buf, cfg(WordWrap::On, 80, 60), 0.0, 19.0);
        assert_eq!(top, 0.0);
        assert_eq!(vm.wrapping_column(), Some(60));
        // 160 columns at 60 per line: 3 view lines, re-wrapped immediately
        assert_eq!(vm.view_line_count(&buf), 3);
        assert!(view_lines(&vm, &buf).iter().all(|l| l.len() <= 60));
    }

    // spec: editor-view/word-wrap
    #[test]
    fn wrapping_column_per_mode() {
        assert_eq!(cfg(WordWrap::Off, 80, 100).wrapping_column(), None);
        assert_eq!(cfg(WordWrap::On, 80, 100).wrapping_column(), Some(100));
        assert_eq!(
            cfg(WordWrap::WordWrapColumn, 80, 100).wrapping_column(),
            Some(80)
        );
        assert_eq!(cfg(WordWrap::Bounded, 80, 100).wrapping_column(), Some(80));
        assert_eq!(cfg(WordWrap::Bounded, 80, 60).wrapping_column(), Some(60));
    }

    // spec: editor-view/word-wrap
    #[test]
    fn toggle_word_wrap() {
        let buf = TextBuffer::from_text(&"word ".repeat(60), Eol::Lf);
        let mut vm = small(&buf, cfg(WordWrap::Off, 80, 40));
        assert_eq!(vm.view_line_count(&buf), 1);
        let (mode, _) = vm.toggle_word_wrap(&buf, 0.0, 19.0);
        assert_eq!(mode, WordWrap::On);
        assert!(vm.view_line_count(&buf) > 1);
        let (mode, _) = vm.toggle_word_wrap(&buf, 0.0, 19.0);
        assert_eq!(mode, WordWrap::Off);
        assert_eq!(vm.view_line_count(&buf), 1);
        // anything but off toggles to off
        assert_eq!(toggled(WordWrap::Bounded), WordWrap::Off);
        assert_eq!(toggled(WordWrap::WordWrapColumn), WordWrap::Off);
    }

    // spec: editor-view/line-numbers
    #[test]
    fn wrapped_continuation_has_no_number() {
        let buf = TextBuffer::from_text("abcdefghij\nxy", Eol::Lf);
        let vm = small(&buf, cfg(WordWrap::WordWrapColumn, 4, 100));
        assert_eq!(vm.view_line_count(&buf), 4);
        assert_eq!(vm.line_number(&buf, 0), Some(1));
        assert_eq!(vm.line_number(&buf, 1), None);
        assert_eq!(vm.line_number(&buf, 2), None);
        assert_eq!(vm.line_number(&buf, 3), Some(2));
        assert!(vm.is_first_segment(&buf, 0));
        assert!(!vm.is_first_segment(&buf, 1));
    }

    fn ctx(vm: &WrappedViewModel) -> CursorContext<'_> {
        CursorContext {
            view: vm,
            tab_size: 4,
            page_size: 2,
        }
    }

    fn doc_at(text: &str, at: Position) -> Document {
        let mut d = Document::from_text(text, Eol::Lf);
        d.set_selections(&[Selection::cursor(at)], 0);
        d
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn down_moves_within_a_wrapped_line() {
        let mut d = doc_at("aaaa bbbb cccc\nzz", Position::new(0, 2));
        let vm = small(d.buffer(), cfg(WordWrap::WordWrapColumn, 10, 100));
        assert_eq!(vm.view_line_count(d.buffer()), 3);
        let mut c = Cursors::new();
        assert!(c.execute("cursorDown", &mut d, &ctx(&vm)));
        let p = d.selections().primary().active;
        // second view line of model line 0: visible column 2 -> byte 12
        assert_eq!(p, Position::new(0, 12));
        assert_eq!(
            vm.model_to_view(d.buffer(), p),
            ViewPosition { line: 1, column: 2 }
        );
        // up returns to the first view line
        assert!(c.execute("cursorUp", &mut d, &ctx(&vm)));
        assert_eq!(d.selections().primary().active, Position::new(0, 2));
        // down twice reaches the next model line
        c.execute("cursorDown", &mut d, &ctx(&vm));
        c.execute("cursorDown", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(1, 2));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn end_on_a_wrapped_line() {
        let mut d = doc_at("aaaa bbbb cccc dddd eeee", Position::new(0, 0));
        let vm = small(d.buffer(), cfg(WordWrap::WordWrapColumn, 10, 100));
        let mut c = Cursors::new();
        c.execute("cursorEnd", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 10));
        assert_eq!(
            c.view_position(&d, &vm, 0),
            Some(ViewPosition {
                line: 0,
                column: 10
            })
        );
        c.execute("cursorEnd", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 24));
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn end_twice_goes_to_segment_end_then_model_line_end() {
        let mut d = doc_at("aaaa bbbb cccc dddd eeee", Position::new(0, 10));
        let vm = small(d.buffer(), cfg(WordWrap::WordWrapColumn, 10, 100));
        let mut c = Cursors::new();
        c.execute("cursorEnd", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 20));
        // still shown on the second view line, at its end
        assert_eq!(
            c.view_position(&d, &vm, 0),
            Some(ViewPosition {
                line: 1,
                column: 10
            })
        );
        c.execute("cursorEnd", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 24));
        assert_eq!(
            c.view_position(&d, &vm, 0),
            Some(ViewPosition { line: 2, column: 4 })
        );
        c.execute("cursorEnd", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 24));
        // any other move clears the affinity; a selection change behind its back too
        let mut c2 = Cursors::new();
        d.set_selections(&[Selection::cursor(Position::new(0, 10))], 0);
        c2.execute("cursorEnd", &mut d, &ctx(&vm));
        c2.execute("cursorLeft", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 19));
        d.set_selections(&[Selection::cursor(Position::new(0, 20))], 0);
        assert_eq!(
            c2.view_position(&d, &vm, 0),
            Some(ViewPosition { line: 2, column: 0 })
        );
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn end_then_down_keeps_the_column_on_the_next_view_line() {
        let mut d = doc_at("aaaa bbbb cccc dddd eeee", Position::new(0, 2));
        let vm = small(d.buffer(), cfg(WordWrap::WordWrapColumn, 10, 100));
        let mut c = Cursors::new();
        c.execute("cursorEnd", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 10));
        assert_eq!(
            c.view_position(&d, &vm, 0),
            Some(ViewPosition {
                line: 0,
                column: 10
            })
        );
        // visible column 10 on the next view line "cccc dddd " is its end (a wrap point again)
        c.execute("cursorDown", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 20));
        assert_eq!(
            c.view_position(&d, &vm, 0),
            Some(ViewPosition {
                line: 1,
                column: 10
            })
        );
        // the next one lands on the last view line, clamped to its end
        c.execute("cursorDown", &mut d, &ctx(&vm));
        assert_eq!(
            c.view_position(&d, &vm, 0),
            Some(ViewPosition { line: 2, column: 4 })
        );
        // and Up from a Left-affinity position moves from the line it is shown on
        d.set_selections(&[Selection::cursor(Position::new(0, 10))], 0);
        let mut c = Cursors::new();
        c.execute("cursorEnd", &mut d, &ctx(&vm));
        c.execute("cursorUp", &mut d, &ctx(&vm));
        assert_eq!(
            c.view_position(&d, &vm, 0),
            Some(ViewPosition {
                line: 0,
                column: 10
            })
        );
    }

    // spec: editor-view/cursor-movement-commands
    #[test]
    fn home_end_page_and_insert_cursor_use_view_lines() {
        let text = "    aaaa bbbb cccc dddd eeee";
        let mut d = doc_at(text, Position::new(0, 17));
        let vm = small(d.buffer(), cfg(WordWrap::WordWrapColumn, 12, 100));
        let mut c = Cursors::new();
        // view lines: "    aaaa " "bbbb " "cccc " "dddd " "eeee"; cursor 17 is in "cccc "
        assert_eq!(vm.view_line(d.buffer(), 2), "cccc ");
        d.set_selections(&[Selection::cursor(Position::new(0, 11))], 0);
        // Home on a continuation line goes to the start of that view line
        c.execute("cursorHome", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 9));
        // Home at the start of a continuation: it is not the first segment, but the cursor
        // is already at the view line's beginning, so it goes to the model line's start
        c.execute("cursorHome", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 4));
        // End in the middle of a wrapped view line goes to the end of that view line
        d.set_selections(&[Selection::cursor(Position::new(0, 11))], 0);
        c.execute("cursorEnd", &mut d, &ctx(&vm));
        assert_eq!(d.selections().primary().active, Position::new(0, 14));
        // page down moves page_size (2) view lines
        d.set_selections(&[Selection::cursor(Position::new(0, 1))], 0);
        let mut c = Cursors::new();
        c.execute("cursorPageDown", &mut d, &ctx(&vm));
        assert_eq!(
            vm.model_to_view(d.buffer(), d.selections().primary().active)
                .line,
            2
        );
        // insertCursorBelow adds a cursor on the next view line
        d.set_selections(&[Selection::cursor(Position::new(0, 2))], 0);
        let mut c = Cursors::new();
        c.execute("editor.action.insertCursorBelow", &mut d, &ctx(&vm));
        let sels = d.selections().as_slice();
        assert_eq!(sels.len(), 2);
        let lines: Vec<u32> = sels
            .iter()
            .map(|s| vm.model_to_view(d.buffer(), s.active).line)
            .collect();
        assert_eq!(lines, [0, 1]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn model_view_round_trip_and_spans() {
        let buf = TextBuffer::from_text("abcdefghij\nxy\nklmnopq", Eol::Lf);
        let vm = small(&buf, cfg(WordWrap::WordWrapColumn, 4, 100));
        assert_eq!(vm.view_line_span(&buf, 1), (0, 4..8));
        assert_eq!(vm.view_line_span(&buf, 2), (0, 8..10));
        assert_eq!(vm.view_line_span(&buf, 3), (1, 0..2));
        for line in 0..buf.line_count() {
            for col in 0..=buf.line_len(line) {
                let p = Position::new(line, col);
                assert_eq!(vm.view_to_model(&buf, vm.model_to_view(&buf, p)), p);
            }
        }
        // a view column past the segment clamps to its end
        assert_eq!(
            vm.view_to_model(
                &buf,
                ViewPosition {
                    line: 1,
                    column: 99
                }
            ),
            Position::new(0, 8)
        );
    }

    // --- WrapMap ---

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: u32) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from((self.0 >> 33) % u64::from(n)).unwrap_or(0)
        }
    }

    fn lb(count: u32) -> Option<LineBreaks> {
        (count > 1).then(|| LineBreaks {
            offsets: (1..count).map(|k| k * 10).collect(),
            indent: count,
        })
    }

    fn check_map(m: &WrapMap, naive: &[u32], stride: usize) {
        assert_eq!(m.line_count() as usize, naive.len());
        let mut acc = 0;
        for (i, &c) in naive.iter().enumerate() {
            if i % stride != 0 {
                acc += c;
                continue;
            }
            let i32_ = u32::try_from(i).unwrap_or(0);
            assert_eq!(m.prefix(i32_), acc, "prefix {i}");
            assert_eq!(m.count(i32_), c);
            for seg in 0..c {
                assert_eq!(m.locate(acc + seg), (i32_, seg));
            }
            assert_eq!(m.breaks(i32_).is_some(), c > 1);
            if let Some(b) = m.breaks(i32_) {
                assert_eq!(b.indent, c, "breaks follow their line at {i}");
            }
            acc += c;
        }
        assert_eq!(m.total(), acc);
        // past the end clamps to the last view line
        if let Some(&last) = naive.last() {
            assert_eq!(
                m.locate(acc + 5),
                (u32::try_from(naive.len() - 1).unwrap_or(0), last - 1)
            );
        }
    }

    // spec: editor-view/word-wrap
    #[test]
    fn wrap_map_matches_a_naive_model_under_random_ops() {
        // (initial lines, max replaced, max inserted, ops, check stride)
        for (init, max_old, max_new, ops, stride) in
            [(50u32, 4u32, 5u32, 400, 1usize), (6000, 5000, 6000, 40, 41)]
        {
            for seed in [1u64, 2, 3] {
                let mut rng = Lcg(seed);
                let mut naive: Vec<u32> = (0..init).map(|_| 1 + rng.next(4)).collect();
                let mut m = WrapMap::from_parts(
                    &naive,
                    naive
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &c)| lb(c).map(|b| (u32::try_from(i).unwrap_or(0), b)))
                        .collect(),
                );
                check_map(&m, &naive, stride);
                for _ in 0..ops {
                    let n = u32::try_from(naive.len()).unwrap_or(0);
                    match rng.next(3) {
                        0 if n > 0 => {
                            let i = rng.next(n);
                            let c = 1 + rng.next(5);
                            naive[i as usize] = c;
                            m.set(i, c, lb(c));
                        }
                        _ => {
                            let start = rng.next(n + 1);
                            let old = rng.next((n - start).min(max_old) + 1);
                            let new_len = rng.next(max_new + 1);
                            let new: Vec<u32> = (0..new_len).map(|_| 1 + rng.next(4)).collect();
                            if naive.len() - old as usize + new.len() == 0 {
                                continue;
                            }
                            naive.splice(
                                start as usize..(start + old) as usize,
                                new.iter().copied(),
                            );
                            m.splice(start, old, new.iter().map(|&c| (c, lb(c))).collect());
                        }
                    }
                    check_map(&m, &naive, stride);
                }
            }
        }
    }

    // spec: editor-view/word-wrap
    #[test]
    fn wrap_map_blocks_split_and_merge() {
        let mut m = WrapMap::unwrapped(1000);
        assert_eq!(m.block_count(), 1);
        m.splice(500, 0, (0..20_000).map(|_| (2, lb(2))).collect());
        assert!(m.block_count() >= 10, "{}", m.block_count());
        assert_eq!(m.line_count(), 21_000);
        assert_eq!(m.total(), 1000 + 20_000 * 2);
        // removing nearly everything merges the blocks back
        m.splice(10, 20_900, Vec::new());
        assert_eq!(m.line_count(), 100);
        assert!(m.block_count() <= 2, "{}", m.block_count());
        assert_eq!(m.locate(m.total()), (99, 0));
    }

    // --- edits ---

    fn lcg_text(rng: &mut Lcg) -> String {
        let words = [
            "foo",
            "bar",
            "a",
            "bazquux",
            "(x)",
            "path/to",
            "\u{4e2d}\u{6587}",
            "    ",
            "\t",
        ];
        let mut s = String::new();
        for _ in 0..rng.next(14) {
            s.push_str(words[rng.next(u32::try_from(words.len()).unwrap_or(1)) as usize]);
            if rng.next(4) != 0 {
                s.push(' ');
            }
            if rng.next(9) == 0 {
                s.push('\n');
            }
        }
        s
    }

    fn assert_same_view(a: &WrappedViewModel, b: &WrappedViewModel, buf: &TextBuffer) {
        assert_eq!(a.view_line_count(buf), b.view_line_count(buf));
        for i in 0..a.view_line_count(buf) {
            assert_eq!(
                a.view_line_span(buf, i),
                b.view_line_span(buf, i),
                "span {i}"
            );
            assert_eq!(
                a.view_line_indent(buf, i),
                b.view_line_indent(buf, i),
                "indent {i}"
            );
        }
    }

    fn random_edit(rng: &mut Lcg, buf: &mut TextBuffer) -> LineChange {
        let n = buf.line_count();
        let l1 = rng.next(n);
        let l2 = (l1 + rng.next(3)).min(n - 1);
        let a = buf.validate_position(Position::new(l1, rng.next(40)));
        let b = buf.validate_position(Position::new(l2, rng.next(40)));
        let range = TextRange::ordered(a, b);
        let text = lcg_text(rng);
        let new_lines = u32::try_from(text.matches('\n').count()).unwrap_or(0) + 1;
        buf.apply_edits(&[(range, text)]).expect("edit");
        LineChange {
            start_line: range.start.line,
            old_line_count: range.end.line - range.start.line + 1,
            new_line_count: new_lines,
        }
    }

    // spec: editor-view/word-wrap
    #[test]
    fn edits_keep_a_small_document_identical_to_a_fresh_wrap() {
        for seed in [11u64, 12, 13] {
            let mut rng = Lcg(seed);
            let mut buf = TextBuffer::from_text(&lcg_text(&mut rng).repeat(6), Eol::Lf);
            let c = cfg(WordWrap::WordWrapColumn, 12, 100);
            let mut vm = small(&buf, c);
            for _ in 0..120 {
                let change = random_edit(&mut rng, &mut buf);
                vm.on_edit(&buf, change);
                assert_same_view(&vm, &small(&buf, c), &buf);
            }
        }
    }

    // --- large documents ---

    fn large_text(lines: u32) -> String {
        let mut s = String::new();
        for i in 0..lines {
            s.push_str(&"word ".repeat((i % 9) as usize));
            s.push_str("end");
            s.push('\n');
        }
        s
    }

    fn manual(threshold: u32, chunk: u32) -> WrapTuning {
        WrapTuning {
            large_threshold: threshold,
            chunk_lines: chunk,
            worker: WorkerMode::Manual,
            apply_budget: Duration::from_secs(3600),
            ..WrapTuning::default()
        }
    }

    /// Runs the manual worker to the end, applying every chunk.
    fn finish(vm: &mut WrappedViewModel, buf: &TextBuffer) {
        finish_at(vm, buf, 0.0);
    }

    /// Like `finish`, carrying a scroll top through every frame; returns the final one.
    fn finish_at(vm: &mut WrappedViewModel, buf: &TextBuffer, top: f64) -> f64 {
        let mut top = top;
        while vm.run_worker_step() {
            top = vm.prepare_frame(buf, top, 400.0, 19.0).scroll_top;
        }
        top = vm.prepare_frame(buf, top, 400.0, 19.0).scroll_top;
        assert!(vm.is_complete());
        top
    }

    // spec: editor-view/word-wrap
    #[test]
    fn worker_result_equals_synchronous_wrapping_for_more_than_20000_lines() {
        let buf = TextBuffer::from_text(&large_text(25_000), Eol::Lf);
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let reference = WrappedViewModel::new(
            &buf,
            c,
            WrapTuning {
                large_threshold: u32::MAX,
                ..WrapTuning::default()
            },
            no_waker(),
        );
        assert!(reference.is_complete());
        let mut vm = WrappedViewModel::new(&buf, c, manual(20_000, 4096), no_waker());
        assert!(!vm.is_complete());
        // uncomputed lines count as one view line each
        assert_eq!(vm.view_line_count(&buf), buf.line_count());
        finish(&mut vm, &buf);
        assert_same_view(&vm, &reference, &buf);
        assert!(vm.view_line_count(&buf) > buf.line_count());
    }

    // spec: editor-view/word-wrap
    #[test]
    fn default_tuning_chunks_and_a_real_worker_thread_agree_with_sync() {
        let buf = TextBuffer::from_text(&large_text(70_000), Eol::Lf);
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let reference = WrappedViewModel::new(
            &buf,
            c,
            WrapTuning {
                large_threshold: u32::MAX,
                ..WrapTuning::default()
            },
            no_waker(),
        );
        let woken = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&woken);
        let wake_fn: Waker = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let tuning = WrapTuning {
            apply_budget: Duration::from_secs(3600),
            ..WrapTuning::default()
        };
        let mut vm = WrappedViewModel::new(&buf, c, tuning, wake_fn);
        // Poll until done: completion, not timing, ends the loop (a generous cap guards hangs).
        let deadline = Instant::now() + Duration::from_secs(120);
        while !vm.is_complete() {
            assert!(Instant::now() < deadline, "worker did not finish");
            vm.prepare_frame(&buf, 0.0, 400.0, 19.0);
            std::thread::sleep(Duration::from_millis(1));
        }
        // the worker wakes after posting each chunk; the last wake may trail the final apply
        let deadline = Instant::now() + Duration::from_secs(30);
        while woken.load(Ordering::SeqCst) < 2 {
            assert!(Instant::now() < deadline, "missing wake");
            std::thread::yield_now();
        }
        assert_eq!(
            woken.load(Ordering::SeqCst),
            2,
            "one wake per 65,536-line chunk"
        );
        assert_same_view(&vm, &reference, &buf);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn edits_during_the_worker_run_are_not_lost() {
        for seed in [21u64, 22, 23] {
            let mut rng = Lcg(seed);
            let mut buf = TextBuffer::from_text(&large_text(300), Eol::Lf);
            let c = cfg(WordWrap::WordWrapColumn, 12, 100);
            let mut vm = WrappedViewModel::new(&buf, c, manual(50, 16), no_waker());
            assert!(!vm.is_complete());
            for _ in 0..150 {
                if rng.next(2) == 0 {
                    vm.run_worker_step();
                }
                if rng.next(3) == 0 {
                    vm.prepare_frame(&buf, f64::from(rng.next(200)) * 19.0, 400.0, 19.0);
                }
                let change = random_edit(&mut rng, &mut buf);
                vm.on_edit(&buf, change);
            }
            finish(&mut vm, &buf);
            let fresh = WrappedViewModel::new(
                &buf,
                c,
                WrapTuning {
                    large_threshold: u32::MAX,
                    ..WrapTuning::default()
                },
                no_waker(),
            );
            assert_same_view(&vm, &fresh, &buf);
        }
    }

    // spec: editor-view/word-wrap
    #[test]
    fn an_edit_between_snapshot_and_result_is_kept_and_the_rest_shifts() {
        let mut buf = TextBuffer::from_text(&large_text(200), Eol::Lf);
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let mut vm = WrappedViewModel::new(&buf, c, manual(50, 200), no_waker());
        // the snapshot's results are queued (201 lines: two chunks)
        assert!(vm.run_worker_step());
        assert!(vm.run_worker_step());
        // Meanwhile: replace line 5 with three lines (a delta of +2)
        let r = TextRange::new(Position::new(5, 0), Position::new(5, buf.line_len(5)));
        buf.apply_edits(&[(r, "aa bb cc dd ee ff\ngg\nhh".to_string())])
            .expect("edit");
        vm.on_edit(
            &buf,
            LineChange {
                start_line: 5,
                old_line_count: 1,
                new_line_count: 3,
            },
        );
        assert_eq!(vm.version(), 1);
        vm.prepare_frame(&buf, 0.0, 400.0, 19.0);
        assert!(vm.is_complete());
        let fresh = small(&buf, c);
        assert_same_view(&vm, &fresh, &buf);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn a_zero_edit_budget_still_wraps_the_visible_lines_in_one_frame() {
        let mut buf = TextBuffer::from_text(&large_text(2000), Eol::Lf);
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let tuning = WrapTuning {
            edit_budget: Duration::ZERO,
            ..manual(50, 64)
        };
        let mut vm = WrappedViewModel::new(&buf, c, tuning, no_waker());
        finish(&mut vm, &buf);
        let r = TextRange::new(Position::new(5, 0), Position::new(5, buf.line_len(5)));
        let text = vec!["aa bb cc dd ee ff gg"; 100].join("\n");
        buf.apply_edits(&[(r, text)]).expect("edit");
        vm.on_edit(
            &buf,
            LineChange {
                start_line: 5,
                old_line_count: 1,
                new_line_count: 100,
            },
        );
        assert!(!vm.is_complete(), "most of the edit is left to a job");
        vm.prepare_frame(&buf, 0.0, 400.0, 19.0);
        let fresh = small(&buf, c);
        for i in 0..22 {
            assert_eq!(
                vm.view_line_span(&buf, i),
                fresh.view_line_span(&buf, i),
                "visible view line {i}"
            );
        }
    }

    // spec: editor-view/word-wrap
    #[test]
    fn a_huge_paste_keeps_other_lines_and_wraps_the_new_range_on_a_job() {
        let mut buf = TextBuffer::from_text(&large_text(300), Eol::Lf);
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let mut vm = WrappedViewModel::new(&buf, c, manual(50, 64), no_waker());
        finish(&mut vm, &buf);
        let insert = large_text(100); // > 10% of the document
        let r = TextRange::new(Position::new(10, 0), Position::new(10, 0));
        buf.apply_edits(&[(r, insert)]).expect("edit");
        vm.on_edit(
            &buf,
            LineChange {
                start_line: 10,
                old_line_count: 1,
                new_line_count: 101,
            },
        );
        assert!(!vm.is_complete(), "the pasted range goes to a job");
        // every other line kept its wrapping, with no rebuild: lines before and after the
        // paste have their old counts at once, and the pasted lines are placeholders
        let fresh = small(&buf, c);
        let (fm, vmap) = (fresh.map().expect("map"), vm.map().expect("map"));
        for l in (0..10).chain(111..buf.line_count()) {
            assert_eq!(vmap.count(l), fm.count(l), "line {l}");
        }
        assert!((11..110).all(|l| vmap.count(l) == 1));
        finish(&mut vm, &buf);
        assert_same_view(&vm, &small(&buf, c), &buf);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn the_first_visible_model_line_stays_fixed_while_results_arrive() {
        let buf = TextBuffer::from_text(&large_text(25_000), Eol::Lf);
        let lh = 19.0;
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let mut vm = WrappedViewModel::new(&buf, c, manual(20_000, 4096), no_waker());
        let target = 10_000u32;
        let mut top = f64::from(target) * lh + 7.0; // 7 px into the line
        let first_model =
            |vm: &WrappedViewModel, top: f64| vm.view_line_span(&buf, row_of(top, lh)).0;
        for step in 0..20 {
            let u = vm.prepare_frame(&buf, top, 800.0, lh);
            top = u.scroll_top;
            assert_eq!(first_model(&vm, top), target, "frame {step}");
            assert_eq!(top - (top / lh).floor() * lh, 7.0);
            vm.run_worker_step();
        }
        let u = vm.prepare_frame(&buf, top, 800.0, lh);
        assert_eq!(first_model(&vm, u.scroll_top), target);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn visible_lines_are_wrapped_correctly_before_the_worker_finishes() {
        let buf = TextBuffer::from_text(&large_text(25_000), Eol::Lf);
        let lh = 19.0;
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let mut vm = WrappedViewModel::new(&buf, c, manual(20_000, 4096), no_waker());
        let top = vm.prepare_frame(&buf, 12_000.0 * lh, 800.0, lh).scroll_top;
        assert!(!vm.is_complete());
        let first = row_of(top, lh);
        for v in first..first + 40 {
            let (model, span) = vm.view_line_span(&buf, v);
            let full = buf.line(model);
            let (count, br) = wrap_text(
                &BreakClassifier::default(),
                &full,
                4,
                12,
                WrappingIndent::Same,
            );
            let br_len = br.map_or(0, |b| b.offsets.len() + 1);
            assert_eq!(br_len.max(1), count as usize);
            assert!(span.end as usize <= full.len());
            assert!(
                vm.view_line(&buf, v).len() <= 12,
                "line {v} wrapped to the column"
            );
        }
    }

    // spec: editor-view/word-wrap
    #[test]
    fn toggling_and_resizing_a_large_document_keeps_the_anchor() {
        let buf = TextBuffer::from_text(&large_text(25_000), Eol::Lf);
        let lh = 19.0;
        // line 9004 has four words and wraps at 12 columns
        let line = 9_004u32;
        let mut vm = WrappedViewModel::new(
            &buf,
            cfg(WordWrap::Off, 12, 12),
            manual(20_000, 4096),
            no_waker(),
        );
        assert!(vm.is_complete(), "no worker while wrapping is off");
        let top = f64::from(line) * lh;
        let (mode, top) = vm.toggle_word_wrap(&buf, top, lh);
        assert_eq!(mode, WordWrap::On);
        assert!(!vm.is_complete());
        let model_at = |vm: &WrappedViewModel, top: f64| vm.view_line_span(&buf, row_of(top, lh)).0;
        assert_eq!(model_at(&vm, top), line);
        // the toggle really wrapped the neighbourhood at once
        assert!(vm.map().expect("map").count(line) > 1);
        assert!(vm.view_line_count(&buf) > buf.line_count());
        // resize while the worker is running: restarted, anchor kept
        let top = vm.set_config(&buf, cfg(WordWrap::On, 12, 9), top, lh);
        assert_eq!(vm.wrapping_column(), Some(9));
        assert_eq!(model_at(&vm, top), line);
        let narrow = vm.map().expect("map").count(line);
        assert!(narrow > 2, "{narrow}");
        let top = finish_at(&mut vm, &buf, top);
        assert_eq!(model_at(&vm, top), line);
        let (mode, top) = vm.toggle_word_wrap(&buf, top, lh);
        assert_eq!(mode, WordWrap::Off);
        assert_eq!(top, f64::from(line) * lh);
        assert!(vm.is_complete());
    }

    // spec: editor-view/word-wrap
    #[test]
    fn a_failed_worker_degrades_to_visible_range_wrapping() {
        let buf = TextBuffer::from_text(&large_text(25_000), Eol::Lf);
        let lh = 19.0;
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let mut vm = WrappedViewModel::new(&buf, c, manual(20_000, 4096), no_waker());
        vm.run_worker_step();
        vm.kill_workers();
        let top = vm.prepare_frame(&buf, 12_004.0 * lh, 800.0, lh).scroll_top;
        assert!(!vm.is_complete(), "incomplete, not silently done");
        // the visible lines are still wrapped
        let first = row_of(top, lh);
        assert!(vm.view_line_span(&buf, first).0 >= 12_004);
        let model = vm.view_line_span(&buf, first).0;
        assert!(vm.map().expect("map").count(model) > 1 || model % 9 < 4);
        // scrolling elsewhere wraps there
        let at = f64::from(vm.map().expect("map").prefix(7_004)) * lh;
        let top = vm.prepare_frame(&buf, at, 800.0, lh).scroll_top;
        let m = vm.view_line_span(&buf, row_of(top, lh)).0;
        assert_eq!(m, 7_004);
        assert!(vm.map().expect("map").count(7_004) > 1);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn a_document_over_the_byte_limit_uses_the_worker_whatever_its_line_count() {
        let buf = TextBuffer::from_text(&large_text(100), Eol::Lf);
        let c = cfg(WordWrap::WordWrapColumn, 12, 100);
        let tuning = WrapTuning {
            large_bytes: 200,
            ..manual(u32::MAX, 16)
        };
        let mut vm = WrappedViewModel::new(&buf, c, tuning, no_waker());
        assert!(!vm.is_complete());
        finish(&mut vm, &buf);
        assert_same_view(&vm, &small(&buf, c), &buf);
    }
}
