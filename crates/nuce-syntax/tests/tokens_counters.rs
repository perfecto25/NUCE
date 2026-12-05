//! Worker threads and grammar parsing for tokenized documents. These tests read process-wide
//! counters, so they live in their own test binary and run one at a time.
#![cfg(feature = "counters")]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nuce_syntax::tokens::{TokenizedDocument, WorkerMode};
use nuce_syntax::{AssetSource, BuiltinSource, LanguageId, Registry, Waker, counters};
use nuce_text::{Eol, TextBuffer};

static SERIAL: Mutex<()> = Mutex::new(());

fn waker() -> Waker {
    Arc::new(|| {})
}

fn fresh_registry() -> Arc<Registry> {
    Arc::new(Registry::new(vec![
        Arc::new(BuiltinSource) as Arc<dyn AssetSource>
    ]))
}

fn ts() -> LanguageId {
    LanguageId::new("typescript")
}

// spec: syntax-highlighting/tokenization-limits
#[test]
fn a_large_file_starts_no_worker() {
    let _g = SERIAL.lock().unwrap();
    counters::reset();
    let buf = TextBuffer::from_text(&"let a = 1;\n".repeat(300_000), Eol::Lf);
    assert_eq!(buf.line_count(), 300_001);
    let registry = fresh_registry();
    let doc = TokenizedDocument::open(registry.clone(), &ts(), &buf, waker(), WorkerMode::Thread);
    assert!(doc.is_none());
    assert_eq!(counters::worker_threads(), 0);
    assert!(registry.parsed_grammars().is_empty());
}

// spec: syntax-highlighting/background-tokenization
#[test]
fn the_ui_thread_parses_no_grammar_and_the_worker_thread_is_counted() {
    let _g = SERIAL.lock().unwrap();
    counters::reset();
    let buf = TextBuffer::from_text("let a = 1;\nlet b = \"x\";\n", Eol::Lf);

    // Manual mode: no thread, and opening parses nothing; the first step (the worker's job)
    // parses the grammar.
    let registry = fresh_registry();
    let mut doc =
        TokenizedDocument::open(registry.clone(), &ts(), &buf, waker(), WorkerMode::Manual)
            .unwrap();
    assert_eq!(counters::worker_threads(), 0);
    assert!(
        registry.parsed_grammars().is_empty(),
        "open parsed a grammar"
    );
    doc.set_viewport(0..2);
    doc.poll();
    let _ = doc.line_tokens(0);
    let mut edited = buf.clone();
    let edit = vec![(
        nuce_text::Range::new(
            nuce_text::Position::new(0, 0),
            nuce_text::Position::new(0, 0),
        ),
        "x".to_string(),
    )];
    edited.apply_edits(&edit).unwrap();
    doc.accept_edit(&edited, &edit);
    doc.poll();
    assert!(registry.parsed_grammars().is_empty());
    assert_eq!(counters::tokenize_calls(), 0, "a UI-side call tokenized");
    while doc.run_worker_step() {
        doc.poll();
    }
    assert!(
        registry
            .parsed_grammars()
            .contains(&"source.ts".to_string())
    );

    // Thread mode: one worker thread, which parses the grammar.
    counters::reset();
    let registry = fresh_registry();
    let mut doc =
        TokenizedDocument::open(registry.clone(), &ts(), &buf, waker(), WorkerMode::Thread)
            .unwrap();
    assert_eq!(counters::worker_threads(), 1);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !doc.is_fully_tokenized() {
        assert!(Instant::now() < deadline);
        doc.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        registry
            .parsed_grammars()
            .contains(&"source.ts".to_string())
    );
    assert_eq!(counters::worker_threads(), 1);
}
