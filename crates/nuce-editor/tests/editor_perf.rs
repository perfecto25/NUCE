#![allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::format_collect
)]
//! Editor performance gate on the 100 MB LF reference file (contract: `performance/editor-frame-
//! preparation-budget` and `performance/word-wrap-on-large-files`).
//!
//! Run in release mode, single threaded:
//!
//! ```text
//! cargo test --release -p nuce-editor --test editor_perf -- --ignored --nocapture --test-threads=1
//! ```
//!
//! It prints `name=value` lines (`ep_*`) that `scripts/perf/gate.sh` parses, then asserts the
//! budgets. The reference file has the format of `nuce-text`'s `large_file` benchmark (100 MiB of
//! 79 printable ASCII characters per line plus LF, rotated per line); the generator is duplicated
//! here because integration tests cannot share code across crates. The file goes under
//! `CARGO_TARGET_TMPDIR` (never the RAM-backed system temp dir) and is removed afterwards.

mod common;

use nuce_editor::{Editor, ViewModel};
use nuce_render::Fonts;
use nuce_text::io::load_blocking;
use nuce_text::{Document, Eol, Position, Selection};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const FILE_BYTES: usize = 100 * (1 << 20);
const LINE_CHARS: usize = 79;
const REPS: usize = 100;
const FRAME_LIMIT: Duration = Duration::from_millis(16);
const MEDIAN_LIMIT: Duration = Duration::from_millis(4);
const WRAP_1200_LIMIT: Duration = Duration::from_secs(3);
const WRAP_600_LIMIT: Duration = Duration::from_secs(6);

// ------------------------------------------------------------------------------ reference file

struct RefFile {
    dir: PathBuf,
    path: PathBuf,
}

impl Drop for RefFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn line_text(i: usize, alphabet: &[u8]) -> [u8; LINE_CHARS] {
    let mut line = [0u8; LINE_CHARS];
    for (j, b) in line.iter_mut().enumerate() {
        *b = alphabet[(i + j * 7) % alphabet.len()];
    }
    line
}

fn generate() -> RefFile {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("nuce-editor-perf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create target dir");
    let path = dir.join("reference.txt");
    let per_line = LINE_CHARS + 1;
    let lines = (FILE_BYTES + per_line / 2) / per_line;
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&path).unwrap());
    let alphabet: Vec<u8> = (0x20u8..=0x7e).collect();
    for i in 0..lines {
        out.write_all(&line_text(i, &alphabet)).unwrap();
        out.write_all(b"\n").unwrap();
    }
    out.flush().unwrap();
    drop(out);
    RefFile { dir, path }
}

fn load(file: &RefFile) -> Document {
    Document::from_loaded(load_blocking(&file.path, Eol::Lf).expect("load reference file"))
}

// ---------------------------------------------------------------------------------- helpers

fn metric(name: &str, value: impl std::fmt::Display) {
    println!("{name}={value}");
}

fn us(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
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
            "editor budgets exceeded:\n{}",
            self.0.join("\n")
        );
    }
}

/// Median and maximum of `samples`.
fn stats(samples: &mut [Duration]) -> (Duration, Duration) {
    samples.sort_unstable();
    (samples[samples.len() / 2], samples[samples.len() - 1])
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Ctx {
    fonts: Fonts,
    ed: Editor,
}

impl Ctx {
    fn new(file: &RefFile, width: f64) -> Self {
        let mut fonts = common::fonts();
        let mut ed = Editor::new(load(file), common::options());
        ed.set_size(width, 800.0, 1.0);
        ed.set_focus(true);
        let _ = ed.paint(&mut fonts, Instant::now());
        Self { fonts, ed }
    }

    fn paint(&mut self) -> Duration {
        let t = Instant::now();
        let r = self.ed.paint(&mut self.fonts, t);
        std::hint::black_box(&r.scene);
        t.elapsed()
    }

    fn line_height(&self) -> f64 {
        self.ed.metrics().line_height
    }

    /// The model line shown at the top of the viewport.
    fn top_model_line(&self) -> u32 {
        let vl = (self.ed.scroll().top() / self.line_height()) as u32;
        self.ed
            .view()
            .view_line_span(self.ed.document().buffer(), vl)
            .0
    }

    /// Scrolls so that model line `line` is at the top (wrap off, or wrapping complete at 1200).
    fn scroll_to_line(&mut self, line: u32) {
        let top = f64::from(line) * self.line_height();
        self.ed.scroll_mut().set_top(top);
        self.paint();
    }

    fn put_cursor(&mut self, line: u32, col: u32) {
        let p = Position::new(line, col);
        self.ed
            .document_mut()
            .set_selections(&[Selection::new(p, p)], 0);
    }

    /// 100 random scroll jumps; every one is `set_top` plus preparing the frame.
    fn jumps(&mut self, rng: &mut Rng) -> Vec<Duration> {
        let mut v = Vec::with_capacity(REPS);
        for _ in 0..REPS {
            let t = Instant::now();
            let max = self.ed.scroll().max_top();
            self.ed.scroll_mut().set_top(rng.unit() * max);
            self.paint();
            v.push(t.elapsed());
        }
        v
    }

    /// Prepares frames until wrapping completes (at most 60 s), timing each one and checking
    /// that the first visible model line never moves. Returns (time to complete, max frame).
    fn drain(
        &mut self,
        what: &str,
        first: u32,
        b: &mut Budgets,
        calls: &mut Vec<Duration>,
    ) -> Duration {
        let start = Instant::now();
        let mut moved = 0u32;
        while !self.ed.view().is_complete() {
            calls.push(self.paint());
            if self.top_model_line() != first {
                moved += 1;
            }
            if start.elapsed() > Duration::from_secs(60) {
                b.fail(format!("{what}: wrapping did not finish in 60 s"));
                break;
            }
            std::thread::sleep(Duration::from_micros(500));
        }
        let took = start.elapsed();
        if moved > 0 {
            b.fail(format!(
                "{what}: the first visible model line ({first}) moved in {moved} frames"
            ));
        }
        took
    }

    fn timed<T>(calls: &mut Vec<Duration>, f: impl FnOnce() -> T) -> T {
        let t = Instant::now();
        let r = f();
        calls.push(t.elapsed());
        r
    }
}

// ------------------------------------------------------------------------------------ test

// spec: performance/editor-frame-preparation-budget
// spec: performance/word-wrap-on-large-files
#[test]
#[ignore = "editor benchmark on the 100 MB file: run in release via the perf gate"]
fn editor_budgets_on_the_100mb_reference_file() {
    let file = generate();
    let mut b = Budgets::default();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let alphabet: Vec<u8> = (0x20u8..=0x7e).collect();

    // ---- 1200 px: jumps with wrap off, typing, wrap toggle, jumps with wrap on ----
    {
        let mut c = Ctx::new(&file, 1200.0);
        let lines = c.ed.document().buffer().line_count();
        metric("ep_lines", lines);

        let (med, max) = stats(&mut c.jumps(&mut rng));
        metric("ep_jump_wrap_off_median_us", us(med));
        metric("ep_jump_wrap_off_max_us", us(max));
        b.lt("scroll jump wrap off median", med, MEDIAN_LIMIT);
        b.lt("scroll jump wrap off max", max, FRAME_LIMIT);

        // Typing in the middle: type one character, then prepare the next frame.
        let mid = lines / 2;
        c.scroll_to_line(mid);
        c.put_cursor(mid + 10, 40);
        let mut typing = Vec::with_capacity(REPS);
        for _ in 0..REPS {
            let t = Instant::now();
            c.ed.execute_type("x", &mut c.fonts, t);
            c.paint();
            typing.push(t.elapsed());
        }
        let (med, max) = stats(&mut typing);
        metric("ep_type_median_us", us(med));
        metric("ep_type_max_us", us(max));
        b.lt("type plus frame median", med, MEDIAN_LIMIT);
        b.lt("type plus frame max", max, FRAME_LIMIT);

        // Wrap on at 1200 px (nothing wraps): every call stays under 16 ms.
        c.scroll_to_line(mid);
        let mut calls = Vec::new();
        let expect = c.top_model_line();
        let start = Instant::now();
        Ctx::timed(&mut calls, || {
            c.ed.execute("editor.action.toggleWordWrap", &mut c.fonts, start)
        });
        calls.push(c.paint());
        c.drain("wrap on at 1200 px", expect, &mut b, &mut calls);
        let whole = start.elapsed();
        metric("ep_wrap_1200_ms", ms(whole));
        b.lt("wrapping at 1200 px", whole, WRAP_1200_LIMIT);

        let (med, max) = stats(&mut c.jumps(&mut rng));
        metric("ep_jump_wrap_on_median_us", us(med));
        metric("ep_jump_wrap_on_max_us", us(max));
        b.lt("scroll jump wrap on median", med, MEDIAN_LIMIT);
        b.lt("scroll jump wrap on max", max, FRAME_LIMIT);

        let now = Instant::now();
        Ctx::timed(&mut calls, || {
            c.ed.execute("editor.action.toggleWordWrap", &mut c.fonts, now)
        });
        calls.push(c.paint());
        let (_, max) = stats(&mut calls);
        metric("ep_wrap_1200_max_call_us", us(max));
        b.lt("wrap at 1200 px: slowest call or frame", max, FRAME_LIMIT);
    }

    // ---- 600 px: every line wraps; edits, paste and resize ----
    {
        let mut c = Ctx::new(&file, 600.0);
        let lines = c.ed.document().buffer().line_count();
        let mid = lines / 2;
        c.scroll_to_line(mid);
        let mut calls = Vec::new();

        let expect = c.top_model_line();
        let start = Instant::now();
        Ctx::timed(&mut calls, || {
            c.ed.execute("editor.action.toggleWordWrap", &mut c.fonts, start)
        });
        calls.push(c.paint());
        c.drain("wrap on at 600 px", expect, &mut b, &mut calls);
        let whole = start.elapsed();
        metric("ep_wrap_600_ms", ms(whole));
        b.lt("wrapping at 600 px", whole, WRAP_600_LIMIT);
        if c.ed.view().view_line_count(c.ed.document().buffer()) <= lines {
            b.fail("600 px: lines did not wrap".to_owned());
        }

        // 40 Enters, each followed by a frame.
        let top0 = c.top_model_line();
        let base = c.top_model_line() + 3;
        for k in 0..40u32 {
            c.put_cursor(base + k % 5, 10);
            let now = Instant::now();
            Ctx::timed(&mut calls, || c.ed.execute_type("\n", &mut c.fonts, now));
            calls.push(c.paint());
        }
        c.drain("after Enters", top0, &mut b, &mut calls);
        // 40 joins (Delete at the end of a line), each followed by a frame.
        for k in 0..40u32 {
            let l = base + k % 5;
            let end = c.ed.document().buffer().line_len(l);
            c.put_cursor(l, end);
            let now = Instant::now();
            Ctx::timed(&mut calls, || {
                c.ed.execute("deleteRight", &mut c.fonts, now)
            });
            calls.push(c.paint());
        }
        c.drain("after joins", top0, &mut b, &mut calls);

        // One 1,500-line paste.
        let mut text = String::with_capacity(1_500 * (LINE_CHARS + 1));
        for i in 0..1_500 {
            text.push_str(std::str::from_utf8(&line_text(i, &alphabet)).unwrap());
            text.push('\n');
        }
        let l = c.top_model_line() + 5;
        c.put_cursor(l, 0);
        let now = Instant::now();
        Ctx::timed(&mut calls, || {
            c.ed.paste_text(Some(text), &mut c.fonts, now)
        });
        calls.push(c.paint());
        // The paste moves the caret 1,500 lines down and the first frame reveals it, so the
        // expected top is the one after that frame; wrapping must not move it afterwards.
        let after_paste = c.top_model_line();
        c.drain("after paste", after_paste, &mut b, &mut calls);

        // One resize.
        let expect = c.top_model_line();
        Ctx::timed(&mut calls, || c.ed.set_size(580.0, 800.0, 1.0));
        calls.push(c.paint());
        c.drain("after resize", expect, &mut b, &mut calls);

        let now = Instant::now();
        Ctx::timed(&mut calls, || {
            c.ed.execute("editor.action.toggleWordWrap", &mut c.fonts, now)
        });
        calls.push(c.paint());

        let (_, max) = stats(&mut calls);
        metric("ep_wrap_600_max_call_us", us(max));
        b.lt("wrap at 600 px: slowest call or frame", max, FRAME_LIMIT);
    }

    drop(file);
    b.finish();
}
