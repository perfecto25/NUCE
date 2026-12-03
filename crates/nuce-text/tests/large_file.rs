//! Large-file performance gate (contract: `performance/large-file-budgets`).
//!
//! Run in release mode, single threaded (the counting allocator is process-wide):
//!
//! ```text
//! cargo test --release -p nuce-text --test large_file -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Each test prints `name=value` lines that `scripts/perf/gate.sh` parses, then asserts the
//! budgets. The reference file is `FILE_BYTES` = 100 * 2^20 bytes of lines with 79 printable
//! ASCII characters plus the line break. An LF line is 80 bytes, so the LF file has exactly
//! `FILE_BYTES / 80` = `1_310_720` lines. A CRLF line is 81 bytes, which does not divide
//! `FILE_BYTES`; the CRLF file has `round(FILE_BYTES / 81)` = `1_294_538` lines, i.e. `104_857_578`
//! bytes (22 bytes short of 100 MiB).

#![allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use nuce_text::io::load_blocking;
use nuce_text::{Document, Eol, Position, Selection};

// ------------------------------------------------------------------------ counting allocator

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn add(n: usize) {
    let now = CURRENT.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(now, Relaxed);
}

// SAFETY: forwards every call to `System` and only maintains counters on the side.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            add(layout.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            add(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        CURRENT.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            if new_size >= layout.size() {
                add(new_size - layout.size());
            } else {
                CURRENT.fetch_sub(layout.size() - new_size, Relaxed);
            }
        }
        p
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn current() -> usize {
    CURRENT.load(Relaxed)
}

fn reset_peak() {
    PEAK.store(current(), Relaxed);
}

fn peak() -> usize {
    PEAK.load(Relaxed)
}

// ------------------------------------------------------------------------------ reference files

const FILE_BYTES: usize = 100 * (1 << 20);
const LINE_CHARS: usize = 79;
const WINDOW: usize = 60;
const REPS: usize = 100;

fn line_count_for(eol: &str) -> usize {
    let per_line = LINE_CHARS + eol.len();
    (FILE_BYTES + per_line / 2) / per_line
}

/// A temp directory holding one reference file, removed on drop.
struct RefFile {
    dir: PathBuf,
    path: PathBuf,
    lines: usize,
    bytes: usize,
}

impl Drop for RefFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn generate(name: &str, eol: &str) -> RefFile {
    let dir = std::env::temp_dir().join(format!("nuce-large-file-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join("reference.txt");
    let lines = line_count_for(eol);
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&path).unwrap());
    // 79 printable ASCII characters (0x20..=0x7e), rotated per line so lines differ.
    let alphabet: Vec<u8> = (0x20u8..=0x7e).collect(); // 95 characters
    let mut line = [0u8; LINE_CHARS];
    for i in 0..lines {
        for (j, b) in line.iter_mut().enumerate() {
            *b = alphabet[(i + j * 7) % alphabet.len()];
        }
        out.write_all(&line).unwrap();
        out.write_all(eol.as_bytes()).unwrap();
    }
    out.flush().unwrap();
    drop(out);
    let bytes = lines * (LINE_CHARS + eol.len());
    assert_eq!(std::fs::metadata(&path).unwrap().len() as usize, bytes);
    RefFile {
        dir,
        path,
        lines,
        bytes,
    }
}

fn load(path: &Path) -> Document {
    Document::from_loaded(load_blocking(path, Eol::Lf).expect("load reference file"))
}

fn median<T: Ord + Copy>(v: &mut [T]) -> T {
    v.sort_unstable();
    v[v.len() / 2]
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
    fn lt(&mut self, what: &str, value: f64, budget: f64, unit: &str) {
        if value >= budget {
            self.0.push(format!(
                "{what}: measured {value} {unit}, budget < {budget} {unit}"
            ));
        }
    }
    fn finish(self) {
        assert!(
            self.0.is_empty(),
            "large-file budgets exceeded:\n{}",
            self.0.join("\n")
        );
    }
}

fn metric(name: &str, value: impl std::fmt::Display) {
    println!("{name}={value}");
}

// ----------------------------------------------------------------------------------- tests

// spec: performance/large-file-budgets
#[test]
#[ignore = "large-file benchmark: run in release via the perf gate"]
fn load_within_budget() {
    let mut b = Budgets::default();
    for (name, eol, key) in [
        ("lf", "\n", "tb_load_lf_ms"),
        ("crlf", "\r\n", "tb_load_crlf_ms"),
    ] {
        let f = generate(name, eol);
        let mut times = Vec::new();
        for _ in 0..3 {
            let t = Instant::now();
            let doc = load(&f.path);
            times.push(ms(t.elapsed()));
            // the loaded buffer has the expected line count (+1: the trailing line break)
            assert_eq!(
                doc.buffer().line_count() as usize,
                f.lines + 1,
                "{name} line count"
            );
            assert_eq!(doc.eol(), if eol == "\n" { Eol::Lf } else { Eol::CrLf });
            drop(doc);
        }
        let med = median(&mut times);
        metric(key, med);
        b.lt(key, med as f64, 1000.0, "ms");
    }
    b.finish();
}

// spec: performance/large-file-budgets
#[test]
#[ignore = "large-file benchmark: run in release via the perf gate"]
fn edits_and_line_access_within_budget() {
    let f = generate("lf-edit", "\n");
    let mut doc = load(&f.path);
    let mid = u32::try_from(f.lines / 2).unwrap();

    let (mut typed, mut deleted, mut undone, mut redone) = (vec![], vec![], vec![], vec![]);
    for _ in 0..REPS {
        doc.set_selections(&[Selection::cursor(Position::new(mid, 40))], 0);
        let t = Instant::now();
        doc.type_text("a");
        typed.push(us(t.elapsed()));
        let t = Instant::now();
        doc.delete_left();
        deleted.push(us(t.elapsed()));
        let t = Instant::now();
        assert!(doc.undo());
        undone.push(us(t.elapsed()));
        let t = Instant::now();
        assert!(doc.redo());
        redone.push(us(t.elapsed()));
    }

    let mut b = Budgets::default();
    for (key, v) in [
        ("tb_type", &mut typed),
        ("tb_delete_left", &mut deleted),
        ("tb_undo", &mut undone),
        ("tb_redo", &mut redone),
    ] {
        let med = median(v);
        let max = *v.iter().max().unwrap();
        metric(&format!("{key}_median_us"), med);
        metric(&format!("{key}_max_us"), max);
        b.lt(&format!("{key} median"), med as f64, 1000.0, "us");
        b.lt(&format!("{key} max"), max as f64, 10_000.0, "us");
    }

    // 60 consecutive lines from a seeded random start.
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut windows = Vec::new();
    let max_start = f.lines - WINDOW;
    for _ in 0..REPS {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let start = u32::try_from(seed % max_start as u64).unwrap();
        let t = Instant::now();
        let mut total = 0usize;
        for l in start..start + WINDOW as u32 {
            total += black_box(doc.buffer().line(l)).len();
        }
        windows.push(us(t.elapsed()));
        assert_eq!(
            black_box(total),
            WINDOW * LINE_CHARS,
            "window at line {start}"
        );
    }
    let med = median(&mut windows);
    metric("tb_lines_median_us", med);
    metric("tb_lines_max_us", *windows.iter().max().unwrap());
    b.lt("tb_lines median", med as f64, 500.0, "us");
    b.finish();
}

// spec: performance/large-file-budgets
#[test]
#[ignore = "large-file benchmark: run in release via the perf gate"]
fn memory_within_budget() {
    let f = generate("lf-mem", "\n");
    let size = f.bytes as f64;

    let base = current();
    reset_peak();
    let mut doc = load(&f.path);
    let retained = current().saturating_sub(base);
    let peak_during = peak().saturating_sub(base);
    let retained_ratio = retained as f64 / size;
    let peak_ratio = peak_during as f64 / size;
    metric("tb_retained_ratio", format!("{retained_ratio:.3}"));
    metric("tb_peak_ratio", format!("{peak_ratio:.3}"));

    // 1000 single-character edits in the middle of the buffer, each in its own undo group
    // (`set_selections` at the current cursor ends the open group).
    let mid = u32::try_from(f.lines / 2).unwrap();
    doc.set_selections(&[Selection::cursor(Position::new(mid, 40))], 0);
    let before = current();
    for _ in 0..1000 {
        doc.type_text("x");
        let cursor = doc.selections().primary();
        doc.set_selections(&[cursor], 0);
    }
    let growth = current().saturating_sub(before);
    metric("tb_undo_growth_bytes", growth);
    assert!(doc.can_undo());

    let mut b = Budgets::default();
    b.lt("tb_retained_ratio", retained_ratio, 1.5, "x file size");
    b.lt("tb_peak_ratio", peak_ratio, 2.5, "x file size");
    b.lt("tb_undo_growth_bytes", growth as f64, 1_048_576.0, "bytes");
    b.finish();
}
