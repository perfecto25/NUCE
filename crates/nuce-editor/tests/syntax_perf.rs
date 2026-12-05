#![allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::format_collect,
    clippy::cast_precision_loss
)]
//! Syntax highlighting benchmarks on the reference TypeScript file (contract:
//! `performance/time-to-colored-viewport`, `performance/retokenization-latency` and
//! `performance/background-tokenization-throughput-and-memory`).
//!
//! Run in release mode, single threaded:
//!
//! ```text
//! cargo test --release -p nuce-editor --test syntax_perf -- --ignored --nocapture --test-threads=1
//! ```
//!
//! It prints `name=value` lines (`sp_*`) that `scripts/perf/gate.sh` parses, then asserts the
//! budgets and prints every violated one. The reference file is the vendored colorize fixture
//! `test.ts`, repeated until it has 50,000 lines (built here, never stored).

mod common;

use nuce_editor::Editor;
use nuce_render::Fonts;
use nuce_syntax::{BuiltinSource, LanguageId, Registry, WorkerMode};
use nuce_text::{Document, Eol, Position, Selection};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------------ counting allocator

struct Counting;

/// Live heap bytes (allocated minus freed), across all threads.
static LIVE: AtomicIsize = AtomicIsize::new(0);

fn live() -> isize {
    LIVE.load(Relaxed)
}

// SAFETY: forwards every call to `System` and only maintains a counter on the side.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size() as isize, Relaxed);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size() as isize, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_add(new_size as isize - layout.size() as isize, Relaxed);
        }
        p
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

// ------------------------------------------------------------------------------------ budgets

const LINES: usize = 50_000;
const MIDDLE: u32 = 25_000;
const COLORED_RUNS: usize = 10;
const COLORED_LIMIT: Duration = Duration::from_millis(100);
const TYPED: usize = 100;
const RETOKENIZE_LIMIT: Duration = Duration::from_millis(16);
const TYPE_MEDIAN_LIMIT: Duration = Duration::from_millis(4);
const FRAME_LIMIT: Duration = Duration::from_millis(16);
const FULL_LIMIT: Duration = Duration::from_secs(5);
/// 24 MiB (performance spec).
const HEAP_LIMIT: isize = 24 * 1024 * 1024;
const SIZE: (f64, f64) = (1200.0, 800.0);

fn metric(name: &str, value: impl std::fmt::Display) {
    println!("{name}={value}");
}

fn us(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}

/// Collects budget violations so every metric is printed before the test fails.
#[derive(Default)]
struct Budgets(Vec<String>);

impl Budgets {
    fn lt(&mut self, what: &str, value: Duration, budget: Duration) {
        if value >= budget {
            self.0
                .push(format!("{what}: measured {value:?}, budget < {budget:?}"));
        }
    }
    fn fail(&mut self, msg: String) {
        self.0.push(msg);
    }
    fn finish(self) {
        assert!(
            self.0.is_empty(),
            "syntax budgets exceeded:\n{}",
            self.0.join("\n")
        );
    }
}

/// Median and maximum of `samples`.
fn stats(samples: &mut [Duration]) -> (Duration, Duration) {
    samples.sort_unstable();
    (samples[samples.len() / 2], samples[samples.len() - 1])
}

// ---------------------------------------------------------------------------------- the file

/// The vendored colorize fixture `test.ts`, repeated until it reaches [`LINES`] lines.
fn reference_text() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../nuce-syntax/tests/data/colorize/fixtures/test.ts");
    let one = std::fs::read_to_string(&path).expect("the colorize fixture test.ts");
    let lines: Vec<&str> = one.lines().collect();
    assert!(!lines.is_empty());
    let mut text = String::with_capacity(LINES * 40);
    for i in 0..LINES {
        text.push_str(lines[i % lines.len()]);
        text.push('\n');
    }
    text
}

fn fresh_registry() -> Arc<Registry> {
    Arc::new(Registry::new(vec![Arc::new(BuiltinSource)]))
}

fn typescript() -> LanguageId {
    LanguageId::new("typescript")
}

/// A focused editor over `text`, sized and painted once so the font is measured; no language yet.
fn plain_editor(text: &str, fonts: &mut Fonts) -> Editor {
    let mut e = Editor::new(Document::from_text(text, Eol::Lf), common::options());
    e.set_size(SIZE.0, SIZE.1, 1.0);
    e.set_focus(true);
    let _ = e.paint(fonts, Instant::now());
    e
}

fn paint(e: &mut Editor, fonts: &mut Fonts) -> Duration {
    let t = Instant::now();
    let r = e.paint(fonts, t);
    std::hint::black_box(&r.scene);
    t.elapsed()
}

fn scroll_to_line(e: &mut Editor, line: u32) {
    let top = f64::from(line) * e.metrics().line_height;
    e.scroll_mut().set_top(top);
}

/// Whether every visible line has tokens (heuristic ones count). Wrap is off: view lines are
/// model lines.
fn viewport_colored(e: &Editor) -> bool {
    let count = e.document().buffer().line_count();
    let visible = nuce_editor::view_model::visible_view_lines(
        e.scroll().top(),
        e.layout().height,
        e.metrics().line_height,
        count,
    );
    let Some(t) = e.tokenizer() else { return false };
    !visible.is_empty() && visible.into_iter().all(|l| t.has_tokens(l))
}

/// Time from the open call until every visible line is drawn with tokens, in a fresh registry.
fn time_to_colored(text: &str, fonts: &mut Fonts, middle: bool) -> Duration {
    time_to_colored_as(text, fonts, middle, &typescript())
}

/// Time from the open call until every visible line is drawn with tokens, as `language`.
///
/// `set_language` is treated as the "open call": the editor is built and painted once (which
/// computes the font metrics) before the timer starts, so construction and the first paint are
/// outside the timed window. The `middle` case scrolls and shapes its lines inside it.
fn time_to_colored_as(
    text: &str,
    fonts: &mut Fonts,
    middle: bool,
    language: &LanguageId,
) -> Duration {
    let mut e = plain_editor(text, fonts);
    let registry = fresh_registry();
    let start = Instant::now();
    assert!(e.set_language_with(registry, language, WorkerMode::Thread));
    if middle {
        scroll_to_line(&mut e, MIDDLE);
    }
    loop {
        paint(&mut e, fonts);
        if viewport_colored(&e) {
            return start.elapsed();
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the viewport was not colored in 20 s"
        );
        std::thread::sleep(Duration::from_micros(100));
    }
}

fn settle(d: Duration) {
    // Lets the previous run's worker and its background drop thread finish.
    std::thread::sleep(d);
}

// ------------------------------------------------------------------------------------ tests

// spec: performance/time-to-colored-viewport
#[test]
#[ignore = "syntax benchmark: run in release via the perf gate"]
fn time_to_colored_viewport_top_and_middle() {
    let text = reference_text();
    let mut fonts = common::fonts();
    let mut b = Budgets::default();
    // One throw-away run: page cache and thread pools, not the registry (each run builds its own).
    let _ = time_to_colored(&text, &mut fonts, false);
    settle(Duration::from_millis(300));
    for (name, middle) in [("sp_colored_top", false), ("sp_colored_middle", true)] {
        let mut runs = Vec::new();
        for _ in 0..COLORED_RUNS {
            runs.push(time_to_colored(&text, &mut fonts, middle));
            settle(Duration::from_millis(150));
        }
        let (median, max) = stats(&mut runs);
        metric(&format!("{name}_median_us"), us(median));
        metric(&format!("{name}_max_us"), us(max));
        b.lt(
            &format!("time to colored viewport ({name})"),
            median,
            COLORED_LIMIT,
        );
    }
    b.finish();
}

/// Opens `text` as TypeScript on a thread worker and prepares frames until it is fully
/// tokenized. Returns (time, slowest frame, frames).
fn tokenize_fully(
    e: &mut Editor,
    fonts: &mut Fonts,
    registry: Arc<Registry>,
) -> (Duration, Duration, usize) {
    let start = Instant::now();
    assert!(e.set_language_with(registry, &typescript(), WorkerMode::Thread));
    let mut worst = Duration::ZERO;
    let mut frames = 0;
    loop {
        worst = worst.max(paint(e, fonts));
        frames += 1;
        if e.tokenizer()
            .is_some_and(nuce_syntax::TokenizedDocument::is_fully_tokenized)
        {
            return (start.elapsed(), worst, frames);
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "tokenization did not finish in 60 s"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

// spec: performance/retokenization-latency
#[test]
#[ignore = "syntax benchmark: run in release via the perf gate"]
fn retokenization_after_typing_into_an_identifier() {
    let text = reference_text();
    let mut fonts = common::fonts();
    let mut b = Budgets::default();
    let mut e = plain_editor(&text, &mut fonts);
    tokenize_fully(&mut e, &mut fonts, fresh_registry());

    // An ASCII identifier of at least four letters on or after line 25,000.
    let (line, col) = (MIDDLE..)
        .find_map(|l| {
            let s = e.document().buffer().line(l).into_owned();
            if !s.is_ascii() {
                return None;
            }
            let b = s.as_bytes();
            let start = (0..b.len().saturating_sub(4)).find(|&i| {
                (i == 0 || !b[i - 1].is_ascii_alphanumeric())
                    && b[i..i + 4].iter().all(u8::is_ascii_alphabetic)
            })?;
            Some((l, start as u32 + 2))
        })
        .expect("an identifier after line 25,000");
    scroll_to_line(&mut e, line.saturating_sub(5));
    paint(&mut e, &mut fonts);
    let p = Position::new(line, col);
    e.document_mut().set_selections(&[Selection::new(p, p)], 0);

    let mut latency = Vec::with_capacity(TYPED);
    let mut ui = Vec::with_capacity(TYPED);
    for _ in 0..TYPED {
        let t = Instant::now();
        let _ = e.execute_type("x", &mut fonts, t);
        paint(&mut e, &mut fonts);
        ui.push(t.elapsed());
        // The worker's accurate tokens for the edited version have been applied.
        let tok = e.tokenizer_mut().expect("tokenizer");
        while !tok.is_fully_tokenized() {
            tok.poll();
            std::hint::spin_loop();
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "the edit was not retokenized in 5 s"
            );
        }
        latency.push(t.elapsed());
    }
    let (lat_median, lat_max) = stats(&mut latency);
    let (ui_median, ui_max) = stats(&mut ui);
    metric("sp_retokenize_median_us", us(lat_median));
    metric("sp_retokenize_max_us", us(lat_max));
    metric("sp_edit_frame_median_us", us(ui_median));
    metric("sp_edit_frame_max_us", us(ui_max));
    b.lt(
        "edit to applied accurate tokens, median",
        lat_median,
        RETOKENIZE_LIMIT,
    );
    b.lt("type plus frame, median", ui_median, TYPE_MEDIAN_LIMIT);
    b.lt("type plus frame, max", ui_max, FRAME_LIMIT);
    b.finish();
}

// spec: performance/background-tokenization-throughput-and-memory
#[test]
#[ignore = "syntax benchmark: run in release via the perf gate"]
fn full_tokenization_time_frames_and_token_heap() {
    let text = reference_text();
    let mut fonts = common::fonts();
    let mut b = Budgets::default();
    // The compiled grammar lives in the registry. A first full pass compiles every rule the
    // file reaches, so the measured pass below adds only the document's tokens and line states.
    let registry = fresh_registry();
    {
        let mut warm = plain_editor(&text, &mut fonts);
        tokenize_fully(&mut warm, &mut fonts, registry.clone());
    }
    settle(Duration::from_millis(500));

    let mut e = plain_editor(&text, &mut fonts);
    settle(Duration::from_millis(100));
    let before = live();
    let (took, worst_frame, frames) = tokenize_fully(&mut e, &mut fonts, registry);
    settle(Duration::from_millis(200));
    let held = live() - before;
    let store = e.tokenizer().expect("tokenizer").token_heap_bytes();

    metric("sp_full_ms", took.as_millis());
    metric("sp_full_frames", frames);
    metric("sp_full_frame_max_us", us(worst_frame));
    metric("sp_token_heap_bytes", held.max(0));
    metric("sp_token_store_bytes", store);
    b.lt("full tokenization", took, FULL_LIMIT);
    b.lt(
        "slowest frame during tokenization",
        worst_frame,
        FRAME_LIMIT,
    );
    if held >= HEAP_LIMIT {
        b.fail(format!(
            "token and line-state heap: measured {held} bytes, budget < {HEAP_LIMIT} bytes"
        ));
    }
    b.finish();
}

/// Not budgeted: the cold start of a Markdown file whose fenced code blocks embed other grammars
/// (TypeScript, Rust, JSON, CSS), as a median over [`COLORED_RUNS`] fresh registries.
#[test]
#[ignore = "report-only syntax measurement: run in release via the perf gate"]
fn markdown_with_fenced_code_blocks_cold_start() {
    let mut text =
        String::from("# Notes\n\nSome *prose* with `code` and a [link](https://example.com).\n\n");
    while text.lines().count() < 600 {
        text.push_str("```ts\nconst x: number = 1;\nclass A { f(a: string): void {} }\n```\n\n");
        text.push_str("```rust\nfn main() {\n    let v = vec![1, 2, 3];\n}\n```\n\n");
        text.push_str("```json\n{ \"a\": [1, 2, true] }\n```\n\n");
        text.push_str("```css\na { color: red; }\n```\n\nPlain paragraph text.\n\n");
    }
    let mut fonts = common::fonts();
    let md = LanguageId::new("markdown");
    let _ = time_to_colored_as(&text, &mut fonts, false, &md);
    settle(Duration::from_millis(300));
    let mut runs = Vec::new();
    for _ in 0..COLORED_RUNS {
        runs.push(time_to_colored_as(&text, &mut fonts, false, &md));
        settle(Duration::from_millis(150));
    }
    let (median, max) = stats(&mut runs);
    metric("sp_markdown_colored_median_us", us(median));
    metric("sp_markdown_colored_max_us", us(max));
}

// A cheap guard that the reference file keeps its shape (runs in the normal test pass).
#[test]
fn the_reference_file_has_fifty_thousand_lines_of_typescript() {
    let text = reference_text();
    assert_eq!(text.lines().count(), LINES);
    assert!(text.contains("class "));
}
