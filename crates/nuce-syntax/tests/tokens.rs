//! Tokenized documents and the background worker (`nuce-syntax::tokens`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use nuce_syntax::textmate::encoded;
use nuce_syntax::tokens::{self, TokenizedDocument, WorkerMode};
use nuce_syntax::{LanguageId, LineTokenizer, Registry, TokenizerTuning, Waker};
use nuce_text::{Eol, Position, Range, TextBuffer};

const TEST_TS: &str = include_str!("data/colorize/fixtures/test.ts");

/// Tokenization takes the grammar's lock for every line, so tests that tokenize a lot gain
/// nothing from running at the same time (and run several times slower when they contend).
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn waker() -> Waker {
    Arc::new(|| {})
}

fn ts() -> LanguageId {
    LanguageId::new("typescript")
}

/// `test.ts` repeated to `lines` lines.
fn reference_ts(lines: usize) -> String {
    let src: Vec<&str> = TEST_TS.lines().collect();
    (0..lines)
        .map(|i| src[i % src.len()])
        .collect::<Vec<_>>()
        .join("\n")
}

/// Blocks of four lines, with no `*/` anywhere.
fn synthetic_ts(lines: usize) -> String {
    (0..lines)
        .map(|i| {
            let b = i / 4;
            match i % 4 {
                0 => format!("function f{b}(a: number): number {{"),
                1 => format!("    const value{b} = \"text {b}\" + a * 2;"),
                2 => format!("    return value{b}; // done {b}"),
                _ => "}".to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn buffer(text: &str) -> TextBuffer {
    TextBuffer::from_text(text, Eol::Lf)
}

fn open_manual(buf: &TextBuffer) -> TokenizedDocument {
    open_manual_with(buf, TokenizerTuning::default())
}

fn open_manual_with(buf: &TextBuffer, tuning: TokenizerTuning) -> TokenizedDocument {
    TokenizedDocument::open_with(
        Registry::builtin(),
        &ts(),
        buf,
        waker(),
        WorkerMode::Manual,
        tuning,
    )
    .expect("typescript has a grammar and the document is small")
}

/// Steps the worker and applies its results until it has nothing left to do.
fn run_to_completion(doc: &mut TokenizedDocument) {
    while doc.run_worker_step() {
        doc.poll();
    }
    doc.poll();
}

/// Tokens of every line by a straight top-to-bottom tokenization with the engine.
fn straight(buf: &TextBuffer) -> Vec<Vec<u32>> {
    let grammar = Registry::builtin()
        .grammar_for_language("typescript")
        .unwrap();
    let tokenizer = LineTokenizer::new(grammar);
    let mut state = tokenizer.initial_state();
    (0..buf.line_count())
        .map(|n| {
            let line = buf.line(n);
            let r = tokenizer.tokenize(&line, &state);
            state = r.end_state;
            // Empty lines are stored without tokens.
            if line.is_empty() {
                Vec::new()
            } else {
                r.tokens
            }
        })
        .collect()
}

fn assert_matches_straight(doc: &TokenizedDocument, buf: &TextBuffer) {
    for (n, expected) in straight(buf).into_iter().enumerate() {
        let n = u32::try_from(n).unwrap();
        let (got, heuristic) = doc.line_tokens(n);
        assert!(!heuristic, "line {n} is still heuristic");
        assert_eq!(got, expected, "line {n}: {:?}", buf.line(n));
    }
}

/// Per-byte metadata of a tokenized line.
fn expand(tokens: &[u32], len: usize) -> Vec<u32> {
    let mut out = Vec::new();
    for (i, pair) in tokens.as_chunks::<2>().0.iter().enumerate() {
        let end = tokens.get(2 * (i + 1)).map_or(len, |&s| s as usize);
        out.resize(end, pair[1]);
    }
    out
}

struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }
}

fn p(line: u32, column: u32) -> Position {
    Position::new(line, column)
}

// spec: syntax-highlighting/background-tokenization
#[test]
fn whole_document_is_tokenized_in_the_background() {
    let _serial = serial();
    let buf = buffer(&reference_ts(5_000));
    // Every UI-side call below runs outside a worker scope: a tokenizer call from any of them
    // would panic ("must run on the tokenizer worker, never on the UI thread").
    let mut doc = open_manual(&buf);
    doc.set_viewport(0..40);
    assert!(!doc.poll());
    assert!(
        doc.line_tokens(0).0.is_empty(),
        "no tokens before the worker runs"
    );
    assert!(!doc.has_tokens(0));
    assert!(!doc.is_fully_tokenized());
    assert_eq!(doc.lines_tokenized(), 0);

    run_to_completion(&mut doc);

    assert!(doc.is_fully_tokenized());
    assert_eq!(doc.lines_tokenized(), 5_000);
    assert_matches_straight(&doc, &buf);
}

// spec: syntax-highlighting/background-tokenization
#[test]
fn ui_thread_calls_never_invoke_the_tokenizer_even_with_edits() {
    let _serial = serial();
    let mut buf = buffer(&synthetic_ts(400));
    let mut doc = open_manual(&buf);
    doc.set_viewport(100..140);
    // None of these may tokenize; they would panic if they did.
    for round in 0..20 {
        let line = (round * 17) % 400;
        let edit = vec![(Range::new(p(line, 0), p(line, 0)), "x".to_string())];
        buf.apply_edits(&edit).unwrap();
        doc.accept_edit(&buf, &edit);
        doc.set_viewport(round..round + 40);
        doc.poll();
        let _ = doc.line_tokens(line);
        let _ = doc.is_fully_tokenized();
    }
    assert_eq!(doc.lines_tokenized(), 0);
    assert_eq!(doc.heuristic_lines_tokenized(), 0);
}

// spec: syntax-highlighting/background-tokenization
#[test]
fn stale_results_are_dropped() {
    let _serial = serial();
    let mut buf = buffer(&synthetic_ts(400));
    let mut doc = open_manual(&buf);
    run_to_completion(&mut doc);
    assert!(doc.is_fully_tokenized());

    // Version 1: the worker posts results for it...
    let e1 = vec![(Range::new(p(10, 0), p(10, 0)), "/*".to_string())];
    buf.apply_edits(&e1).unwrap();
    doc.accept_edit(&buf, &e1);
    assert_eq!(doc.version(), 1);
    assert!(doc.run_worker_step());
    // ...but the document moves to version 2 before they are applied.
    let e2 = vec![(Range::new(p(10, 0), p(10, 2)), String::new())];
    buf.apply_edits(&e2).unwrap();
    doc.accept_edit(&buf, &e2);
    assert_eq!(doc.version(), 2);

    let before: Vec<u32> = doc.line_tokens(20).0.to_vec();
    assert!(!doc.poll(), "results for version 1 are not applied");
    assert_eq!(doc.last_result_version(), Some(1));
    assert_eq!(doc.line_tokens(20).0, before);
    assert!(!doc.is_fully_tokenized());

    // The worker's next results are for version 2.
    assert!(doc.run_worker_step());
    doc.poll();
    assert_eq!(doc.last_result_version(), Some(2));
    run_to_completion(&mut doc);
    assert!(doc.is_fully_tokenized());
    assert_matches_straight(&doc, &buf);
}

// spec: syntax-highlighting/retokenization-after-edits
#[test]
fn typing_keeps_colors_until_retokenized() {
    let _serial = serial();
    let mut buf = buffer(&synthetic_ts(400));
    let mut doc = open_manual(&buf);
    run_to_completion(&mut doc);

    // Line 101: `    const value25 = "text 25" + a * 2;`
    let line = 101u32;
    let text = buf.line(line).into_owned();
    let col = u32::try_from(text.find("text").unwrap() + 2).unwrap();
    let old: Vec<u32> = doc.line_tokens(line).0.to_vec();
    let old_bytes = expand(&old, text.len());
    let string_meta = old_bytes[col as usize];
    assert_eq!(
        encoded::token_type(string_meta),
        encoded::StandardTokenType::String
    );

    let edit = vec![(Range::new(p(line, col), p(line, col)), "x".to_string())];
    buf.apply_edits(&edit).unwrap();
    doc.accept_edit(&buf, &edit);

    // Before the worker runs again.
    let new_len = buf.line(line).len();
    let new_bytes = expand(doc.line_tokens(line).0, new_len);
    assert_eq!(new_bytes.len(), new_len);
    assert_eq!(
        new_bytes[col as usize], string_meta,
        "x takes the string token's metadata"
    );
    assert_eq!(new_bytes[..col as usize], old_bytes[..col as usize]);
    assert_eq!(new_bytes[col as usize + 1..], old_bytes[col as usize..]);
    assert!(!doc.is_fully_tokenized());

    run_to_completion(&mut doc);
    assert!(doc.is_fully_tokenized());
    assert_matches_straight(&doc, &buf);
}

// spec: syntax-highlighting/retokenization-after-edits
#[test]
fn local_edit_converges_after_one_line() {
    let _serial = serial();
    let mut buf = buffer(&synthetic_ts(5_000));
    let mut doc = open_manual(&buf);
    run_to_completion(&mut doc);
    assert!(doc.is_fully_tokenized());
    let before = doc.lines_tokenized();

    // Line 2500 is `function f625(a: number): number {`: insert inside the identifier.
    let edit = vec![(Range::new(p(2500, 10), p(2500, 10)), "x".to_string())];
    buf.apply_edits(&edit).unwrap();
    assert!(buf.line(2500).starts_with("function fx625"));
    doc.accept_edit(&buf, &edit);
    run_to_completion(&mut doc);

    assert_eq!(doc.lines_tokenized() - before, 1);
    assert!(doc.is_fully_tokenized());
    assert_matches_straight(&doc, &buf);
}

// spec: syntax-highlighting/retokenization-after-edits
#[test]
fn opening_a_block_comment_retokenizes_to_the_end() {
    let _serial = serial();
    let mut buf = buffer(&synthetic_ts(5_000));
    assert_eq!(buf.line_count(), 5_000);
    let mut doc = open_manual(&buf);
    run_to_completion(&mut doc);
    let before = doc.lines_tokenized();

    let edit = vec![(Range::new(p(9, 0), p(9, 0)), "/*".to_string())];
    buf.apply_edits(&edit).unwrap();
    doc.accept_edit(&buf, &edit);
    run_to_completion(&mut doc);

    assert_eq!(doc.lines_tokenized() - before, 4_991, "lines 9..=4999");
    assert!(doc.is_fully_tokenized());
    assert_matches_straight(&doc, &buf);

    // Every token on those lines carries a `comment.block` scope.
    let grammar = Registry::builtin()
        .grammar_for_language("typescript")
        .unwrap();
    let mut state = grammar.initial_state();
    for n in 0..buf.line_count() {
        let line = buf.line(n);
        let r = grammar.tokenize_line(&line, &state, None);
        if n >= 9 && !line.is_empty() {
            for t in &r.tokens {
                assert!(
                    t.scopes.iter().any(|s| s.starts_with("comment.block")),
                    "line {n} token {t:?}"
                );
            }
        }
        state = r.rule_stack;
    }
}

/// 50,000 lines: 39,900 blank ones (cheap for the forward pass), then `test.ts` repeated.
fn far_document() -> TextBuffer {
    let mut text = "\n".repeat(39_900);
    text.push_str(&reference_ts(10_100));
    let buf = buffer(&text);
    assert_eq!(buf.line_count(), 50_000);
    buf
}

// spec: syntax-highlighting/viewport-tokenization-ahead-of-the-frontier
#[test]
fn jumping_far_ahead_shows_colors_before_the_frontier_arrives() {
    let _serial = serial();
    let buf = far_document();
    let mut doc = open_manual(&buf);
    doc.set_viewport(40_000..40_050);

    // The first step posts heuristic tokens for the visible lines.
    assert!(doc.run_worker_step());
    assert!(doc.poll());
    assert_eq!(
        doc.lines_tokenized(),
        0,
        "the forward frontier has not moved"
    );
    assert_eq!(doc.heuristic_lines_tokenized(), 50);
    assert!(!doc.has_tokens(0));
    assert!(!doc.has_tokens(39_999));
    for n in 40_000..40_050 {
        let (tokens, heuristic) = doc.line_tokens(n);
        assert!(heuristic, "line {n}");
        if !buf.line(n).is_empty() {
            assert!(!tokens.is_empty(), "line {n} is colored");
        }
    }

    // The forward pass takes over; once it passes the visible lines their tokens are accurate
    // and equal a straight tokenization.
    let expected = straight(&buf);
    while doc.line_tokens(40_049).1 || !doc.has_tokens(40_049) {
        assert!(doc.run_worker_step());
        doc.poll();
    }
    assert!(doc.lines_tokenized() >= 40_050);
    assert!(!doc.is_fully_tokenized());
    for n in 40_000..40_050u32 {
        let (tokens, heuristic) = doc.line_tokens(n);
        assert!(!heuristic);
        assert_eq!(tokens, expected[n as usize], "line {n}");
    }
}

// spec: syntax-highlighting/viewport-tokenization-ahead-of-the-frontier
#[test]
fn heuristics_guess_the_state_from_less_indented_lines() {
    let _serial = serial();
    // The viewport starts inside a class body, deep in a document: the guess walks up to the
    // enclosing lines and tokenizes them, so the visible lines are colored as members.
    let buf = buffer(&reference_ts(2_000));
    let mut doc = open_manual(&buf);
    doc.set_viewport(1_200..1_230);
    assert!(doc.run_worker_step());
    doc.poll();
    let expected = straight(&buf);
    let mut same = 0;
    for (n, accurate) in expected.iter().enumerate().take(1_230).skip(1_200) {
        let (tokens, heuristic) = doc.line_tokens(u32::try_from(n).unwrap());
        assert!(heuristic);
        if tokens == accurate.as_slice() {
            same += 1;
        }
    }
    assert!(
        same >= 25,
        "only {same} of 30 heuristic lines match the accurate ones"
    );
}

// spec: syntax-highlighting/tokenization-limits
#[test]
fn large_file_is_not_tokenized() {
    let _serial = serial();
    // 300,001 lines: no worker, no tokens.
    let text = "let a = 1;\n".repeat(300_000);
    let buf = buffer(&text);
    assert_eq!(buf.line_count(), 300_001);
    assert!(tokens::is_too_large_for_tokenization(&buf));
    let started = Instant::now();
    let doc = TokenizedDocument::open(
        Registry::builtin(),
        &ts(),
        &buf,
        waker(),
        WorkerMode::Thread,
    );
    assert!(doc.is_none());
    assert!(started.elapsed() < Duration::from_secs(1));

    // 300,000 lines is still tokenized.
    let text = "let a = 1;\n".repeat(299_999);
    let buf = buffer(&text);
    assert_eq!(buf.line_count(), 300_000);
    assert!(!tokens::is_too_large_for_tokenization(&buf));
    assert!(
        TokenizedDocument::open(
            Registry::builtin(),
            &ts(),
            &buf,
            waker(),
            WorkerMode::Manual
        )
        .is_some()
    );
}

// spec: syntax-highlighting/tokenization-limits
#[test]
fn large_file_size_threshold_is_20_mib_of_utf16() {
    let _serial = serial();
    let limit = tokens::LARGE_FILE_SIZE_THRESHOLD;
    assert_eq!(limit, 20 * 1024 * 1024);
    assert!(!tokens::exceeds_tokenization_limits(limit, 1));
    assert!(tokens::exceeds_tokenization_limits(limit + 1, 1));
    assert!(!tokens::exceeds_tokenization_limits(1, 300_000));
    assert!(tokens::exceeds_tokenization_limits(1, 300_001));

    // Two-byte characters: over 20 MiB of bytes but not over 20 Mi UTF-16 units.
    let under = TextBuffer::from_text(&"é".repeat(limit / 2 + 1000), Eol::Lf);
    assert!(under.len_bytes() > limit);
    assert!(!tokens::is_too_large_for_tokenization(&under));
    // Over 20 Mi UTF-16 units.
    let over = TextBuffer::from_text(&"a".repeat(limit + 1), Eol::Lf);
    assert!(tokens::is_too_large_for_tokenization(&over));
    let exact = TextBuffer::from_text(&"a".repeat(limit), Eol::Lf);
    assert!(!tokens::is_too_large_for_tokenization(&exact));
}

// spec: syntax-highlighting/lazy-grammar-loading
#[test]
fn a_language_without_a_grammar_gets_no_tokenizer() {
    let _serial = serial();
    let buf = buffer("hello");
    assert!(
        TokenizedDocument::open(
            Registry::builtin(),
            &LanguageId::plaintext(),
            &buf,
            waker(),
            WorkerMode::Manual
        )
        .is_none()
    );
}

/// One round of random edits: either one edit or two non-overlapping ones.
fn random_edits(rng: &mut Rng, buf: &TextBuffer) -> Vec<(Range, String)> {
    const POOL: [&str; 14] = [
        "/*", "*/", "\"", "`", "{", "}", "\n", "x", "// c", " ", "'", "é", "\n\n    ", "(",
    ];
    let lines = buf.line_count() as usize;
    let mut edits: Vec<(Range, String)> = Vec::new();
    let count = 1 + usize::from(rng.next(4) == 0);
    let mut floor = 0usize;
    for _ in 0..count {
        if floor >= lines {
            break;
        }
        let line = floor + rng.next(lines - floor);
        let text = buf.line(u32::try_from(line).unwrap());
        let cols: Vec<usize> = text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect();
        let a = cols[rng.next(cols.len())];
        let start = p(u32::try_from(line).unwrap(), u32::try_from(a).unwrap());
        let (end, next_floor) = if rng.next(3) == 0 {
            // delete forward: within the line, or across a few lines
            if rng.next(3) == 0 && line + 1 < lines {
                let end_line = (line + 1 + rng.next(3)).min(lines - 1);
                let t2 = buf.line(u32::try_from(end_line).unwrap());
                let cols2: Vec<usize> = t2
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain(std::iter::once(t2.len()))
                    .collect();
                let b = cols2[rng.next(cols2.len())];
                (
                    p(u32::try_from(end_line).unwrap(), u32::try_from(b).unwrap()),
                    end_line + 1,
                )
            } else {
                let rest: Vec<usize> = cols.iter().copied().filter(|&c| c >= a).collect();
                let b = rest[rng.next(rest.len())];
                (p(start.line, u32::try_from(b).unwrap()), line + 1)
            }
        } else {
            (start, line + 1)
        };
        let insert = if end == start || rng.next(2) == 0 {
            POOL[rng.next(POOL.len())].to_string()
        } else {
            String::new()
        };
        edits.push((Range::new(start, end), insert));
        floor = next_floor;
    }
    edits
}

fn seeded_random_edits(seed: u64, mode: WorkerMode) {
    let mut rng = Rng(seed);
    let mut buf = buffer(&format!("{}\n{}", synthetic_ts(60), reference_ts(160)));
    let mut doc = TokenizedDocument::open_with(
        Registry::builtin(),
        &ts(),
        &buf,
        waker(),
        mode,
        TokenizerTuning {
            // Small batches, so that edits land between them.
            batch_lines: 7,
            ..TokenizerTuning::default()
        },
    )
    .unwrap();
    doc.set_viewport(0..30);

    for round in 0..120 {
        let edits = random_edits(&mut rng, &buf);
        buf.apply_edits(&edits).unwrap();
        doc.accept_edit(&buf, &edits);
        if round % 7 == 0 {
            let top = u32::try_from(rng.next(buf.line_count() as usize)).unwrap();
            doc.set_viewport(top..top + 30);
        }
        if mode == WorkerMode::Manual {
            for _ in 0..rng.next(4) {
                doc.run_worker_step();
                // Sometimes leave the results unpolled: the next edit makes them stale.
                if rng.next(2) == 0 {
                    doc.poll();
                }
            }
        }
    }

    match mode {
        WorkerMode::Manual => run_to_completion(&mut doc),
        WorkerMode::Thread => {
            let deadline = Instant::now() + Duration::from_secs(60);
            while !doc.is_fully_tokenized() {
                assert!(Instant::now() < deadline, "the worker did not finish");
                doc.poll();
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    assert!(doc.is_fully_tokenized());

    // Equal to a fresh tokenization of the final text, and to the engine's.
    let mut fresh = open_manual(&buf);
    run_to_completion(&mut fresh);
    for n in 0..buf.line_count() {
        assert_eq!(
            doc.line_tokens(n),
            fresh.line_tokens(n),
            "seed {seed:#x} line {n}"
        );
    }
    assert_matches_straight(&doc, &buf);
}

// spec: syntax-highlighting/retokenization-after-edits
#[test]
fn random_edits_interleaved_with_worker_steps_match_a_fresh_tokenization() {
    let _serial = serial();
    for seed in [
        0x9e37_79b9_7f4a_7c15,
        0xdead_beef_cafe_f00d,
        0x0123_4567_89ab_cdef,
    ] {
        seeded_random_edits(seed, WorkerMode::Manual);
    }
}

// spec: syntax-highlighting/background-tokenization
#[test]
fn a_real_worker_thread_converges_under_edits() {
    let _serial = serial();
    for seed in [
        0x1357_9bdf_0246_8ace,
        0xfeed_face_0bad_c0de,
        0x0f0f_f0f0_1234_4321,
    ] {
        seeded_random_edits(seed, WorkerMode::Thread);
    }
}

// spec: syntax-highlighting/background-tokenization
#[test]
fn the_worker_thread_wakes_the_ui_and_finishes() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let _serial = serial();
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    let on_wake: Waker = Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    let buf = buffer(&reference_ts(3_000));
    let mut doc = TokenizedDocument::open(
        Registry::builtin(),
        &ts(),
        &buf,
        on_wake,
        WorkerMode::Thread,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !doc.is_fully_tokenized() {
        assert!(Instant::now() < deadline);
        doc.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(wakes.load(Ordering::Relaxed) >= 1);
    assert_matches_straight(&doc, &buf);
}
