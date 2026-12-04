#![allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
//! Release-mode UI-thread latency of word wrap on a huge, fully wrapping document.
//!
//! Run with: `cargo test -p nuce-editor --release --test wrap_perf -- --ignored --nocapture`
//!
//! Every call that the UI thread makes (edits, frame preparation, toggling, resizing) must stay
//! under 16 ms on a 1.31 million line document in which every line wraps.

use nuce_editor::wrap::{LineChange, WrapConfig, WrapTuning, WrappedViewModel};
use nuce_editor::{ViewModel, WordWrap, WrappingIndent};
use nuce_text::{Eol, Position, Range, TextBuffer};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LINES: u32 = 1_310_000;
const LIMIT: Duration = Duration::from_millis(16);

fn cfg(mode: WordWrap, viewport: u32) -> WrapConfig {
    WrapConfig {
        mode,
        word_wrap_column: 80,
        viewport_column: viewport,
        tab_size: 4,
        indent: WrappingIndent::Same,
    }
}

fn line_text(i: u32) -> String {
    // ~78 bytes: wraps into 2-3 view lines at 40 columns
    format!("line {i:07} lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod")
}

struct Stats(Vec<Duration>);
impl Stats {
    fn report(&mut self, name: &str) -> Duration {
        self.0.sort();
        let median = self.0[self.0.len() / 2];
        let max = *self.0.last().expect("samples");
        println!(
            "{name:<28} median {median:>10.2?}  max {max:>10.2?}  (n={})",
            self.0.len()
        );
        max
    }
}

#[test]
#[ignore = "release-mode latency measurement; run explicitly"]
fn ui_thread_calls_stay_under_16_ms_on_a_fully_wrapping_huge_document() {
    let mut text = String::with_capacity(LINES as usize * 80);
    for i in 0..LINES {
        text.push_str(&line_text(i));
        text.push('\n');
    }
    let mut buf = TextBuffer::from_text(&text, Eol::Lf);
    drop(text);
    let lh = 19.0;
    let mut worst = Duration::ZERO;
    let mut check = |s: &mut Stats, name: &str| {
        let m = s.report(name);
        worst = worst.max(m);
        assert!(m < LIMIT, "{name}: max {m:?} >= {LIMIT:?}");
    };

    let mut vm = WrappedViewModel::new(
        &buf,
        cfg(WordWrap::Off, 40),
        WrapTuning::default(),
        Arc::new(|| {}),
    );
    let mut top = 600_000.0 * lh;

    // toggle on, then prepare frames until wrapping completes
    let t = Instant::now();
    let (_, t0) = vm.toggle_word_wrap(&buf, top, lh);
    top = t0;
    let mut s = Stats(vec![t.elapsed()]);
    check(&mut s, "toggle on");
    let whole = Instant::now();
    let first_model = vm.view_line_span(&buf, (top / lh) as u32).0;
    let mut frames = Stats(Vec::new());
    while !vm.is_complete() {
        let t = Instant::now();
        let u = vm.prepare_frame(&buf, top, 800.0, lh);
        frames.0.push(t.elapsed());
        top = u.scroll_top;
        assert_eq!(vm.view_line_span(&buf, (top / lh) as u32).0, first_model);
        assert!(
            whole.elapsed() < Duration::from_secs(60),
            "wrapping did not finish"
        );
        std::thread::sleep(Duration::from_micros(500));
    }
    println!("whole-document wrap: {:?}", whole.elapsed());
    assert!(
        whole.elapsed() < Duration::from_secs(6),
        "wrapping took 6 s or more"
    );
    check(&mut frames, "prepare_frame");
    assert!(vm.view_line_count(&buf) > buf.line_count());

    // edits at scattered lines
    let mut enter = Stats(Vec::new());
    let mut join = Stats(Vec::new());
    let mut edit_frames = Stats(Vec::new());
    for k in 0..40u32 {
        let l = 10_000 + k * 31_337 % (LINES - 20_000);
        let r = Range::new(Position::new(l, 10), Position::new(l, 10));
        buf.apply_edits(&[(r, "\n".to_string())]).expect("edit");
        let t = Instant::now();
        vm.on_edit(
            &buf,
            LineChange {
                start_line: l,
                old_line_count: 1,
                new_line_count: 2,
            },
        );
        enter.0.push(t.elapsed());
        let t = Instant::now();
        top = vm.prepare_frame(&buf, top, 800.0, lh).scroll_top;
        edit_frames.0.push(t.elapsed());
        let end = buf.line_len(l);
        let r = Range::new(Position::new(l, end), Position::new(l + 1, 0));
        buf.apply_edits(&[(r, String::new())]).expect("edit");
        let t = Instant::now();
        vm.on_edit(
            &buf,
            LineChange {
                start_line: l,
                old_line_count: 2,
                new_line_count: 1,
            },
        );
        join.0.push(t.elapsed());
        let t = Instant::now();
        top = vm.prepare_frame(&buf, top, 800.0, lh).scroll_top;
        edit_frames.0.push(t.elapsed());
    }
    check(&mut enter, "Enter");
    check(&mut join, "join lines");
    check(&mut edit_frames, "prepare_frame after Enter/join");

    // pastes: 1,500 lines, and 10% of the document
    for (name, lines) in [
        ("paste 1,500 lines", 1_500u32),
        ("paste 10% of document", LINES / 10),
    ] {
        let mut insert = String::new();
        for i in 0..lines {
            insert.push_str(&line_text(i));
            insert.push('\n');
        }
        let l = 500_000;
        let r = Range::new(Position::new(l, 0), Position::new(l, 0));
        buf.apply_edits(&[(r, insert)]).expect("edit");
        let t = Instant::now();
        vm.on_edit(
            &buf,
            LineChange {
                start_line: l,
                old_line_count: 1,
                new_line_count: lines + 1,
            },
        );
        let mut s = Stats(vec![t.elapsed()]);
        check(&mut s, name);
        // drain the paste's job without exceeding the limit per frame
        let mut frames = Stats(Vec::new());
        let t0 = Instant::now();
        while !vm.is_complete() {
            let t = Instant::now();
            top = vm.prepare_frame(&buf, top, 800.0, lh).scroll_top;
            frames.0.push(t.elapsed());
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "paste wrap did not finish"
            );
            std::thread::sleep(Duration::from_micros(500));
        }
        check(&mut frames, &format!("prepare_frame after {name}"));
    }

    // resize (re-wrap at a new column), then toggle off
    let t = Instant::now();
    top = vm.set_config(&buf, cfg(WordWrap::On, 30), top, lh);
    let mut s = Stats(vec![t.elapsed()]);
    check(&mut s, "set_config (resize)");
    let mut frames = Stats(Vec::new());
    let t0 = Instant::now();
    while !vm.is_complete() {
        let t = Instant::now();
        top = vm.prepare_frame(&buf, top, 800.0, lh).scroll_top;
        frames.0.push(t.elapsed());
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "re-wrap did not finish"
        );
        std::thread::sleep(Duration::from_micros(500));
    }
    check(&mut frames, "prepare_frame after resize");
    let t = Instant::now();
    let _ = vm.toggle_word_wrap(&buf, top, lh);
    let mut s = Stats(vec![t.elapsed()]);
    check(&mut s, "toggle off");
    println!("worst UI-thread call: {worst:?}");
}
