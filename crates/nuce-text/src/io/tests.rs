use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;
use crate::codec::{self, Encoding};
use crate::edit::Document;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nuce-text-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn load_doc(path: &Path) -> Document {
    Document::from_loaded(load_blocking(path, Eol::Lf).unwrap())
}

fn save_doc(d: &mut Document, path: &Path) -> SaveReport {
    save_blocking(&d.snapshot(), path).unwrap()
}

const ENCODINGS: [Encoding; 4] = [
    Encoding::Utf8,
    Encoding::Utf8Bom,
    Encoding::Utf16Le,
    Encoding::Utf16Be,
];

// spec: text-buffer/saving-preserves-encoding-bom-and-eol
#[test]
fn round_trip_is_byte_identical() {
    let dir = TempDir::new("roundtrip");
    for enc in ENCODINGS {
        for text in ["a\nb😀\nc\n", "a\r\nb😀\r\nc\r\n", "no line break é"] {
            let original = codec::encode(text, enc);
            let src = dir.path("src.txt");
            let dst = dir.path("dst.txt");
            std::fs::write(&src, &original).unwrap();
            let mut d = load_doc(&src);
            assert_eq!(d.buffer().encoding(), enc);
            save_doc(&mut d, &dst);
            assert_eq!(std::fs::read(&dst).unwrap(), original, "{enc:?} {text:?}");
        }
    }
}

// spec: text-buffer/saving-preserves-encoding-bom-and-eol
#[test]
fn mixed_line_endings_are_normalized_on_save() {
    let dir = TempDir::new("mixed");
    let (src, dst) = (dir.path("src.txt"), dir.path("dst.txt"));
    std::fs::write(&src, "a\r\nb\r\nc\n").unwrap();
    let mut d = load_doc(&src);
    let report = save_doc(&mut d, &dst);
    assert_eq!(std::fs::read(&dst).unwrap(), b"a\r\nb\r\nc\r\n");
    assert_eq!(report.bytes_written, 9);
}

// spec: text-buffer/saving-preserves-encoding-bom-and-eol
#[test]
fn save_truncates_an_existing_longer_file_and_encodes_per_chunk() {
    let dir = TempDir::new("trunc");
    let dst = dir.path("dst.txt");
    std::fs::write(&dst, "x".repeat(100_000)).unwrap();
    // A text far larger than one rope chunk, with non-BMP characters, in UTF-16.
    let text = "héllo😀 wörld\n".repeat(20_000);
    let src = dir.path("src.txt");
    std::fs::write(&src, codec::encode(&text, Encoding::Utf16Be)).unwrap();
    let mut d = load_doc(&src);
    save_doc(&mut d, &dst);
    assert_eq!(
        std::fs::read(&dst).unwrap(),
        codec::encode(&text, Encoding::Utf16Be)
    );
}

// spec: text-buffer/background-file-loading-and-saving
#[test]
fn missing_file_reports_an_error_naming_the_path() {
    let dir = TempDir::new("missing");
    let path = dir.path("nope.txt");
    let (tx, rx) = mpsc::channel();
    load(&path, Eol::Lf, move |r| tx.send(r).unwrap()).unwrap();
    let err = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap_err();
    assert_eq!(err.kind, io::ErrorKind::NotFound);
    assert_eq!(err.path, path);
    assert!(err.to_string().contains(&path.display().to_string()));
}

// spec: text-buffer/background-file-loading-and-saving
#[test]
fn save_runs_in_the_background_and_reports_errors_with_the_path() {
    let dir = TempDir::new("save");
    let ok_path = dir.path("ok.txt");
    let mut d = Document::from_text("hi\n", Eol::Lf);
    let (tx, rx) = mpsc::channel();
    save(d.snapshot(), &ok_path, move |r| tx.send(r).unwrap()).unwrap();
    let report = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    assert_eq!(report.alt_version_id, d.alternative_version_id());
    assert_eq!(std::fs::read(&ok_path).unwrap(), b"hi\n");

    let bad = dir.path("no-such-dir").join("f.txt");
    let (tx, rx) = mpsc::channel();
    save(d.snapshot(), &bad, move |r| tx.send(r).unwrap()).unwrap();
    let err = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap_err();
    assert_eq!(err.path, bad);
    assert!(err.to_string().contains(&bad.display().to_string()));
}

// spec: text-buffer/background-file-loading-and-saving
#[test]
fn loading_a_100_mb_file_does_not_block_the_caller() {
    let dir = TempDir::new("big");
    let path = dir.path("big.txt");
    // 1 000 000 lines of 99 bytes plus LF = 100 MB, generated before timing starts.
    let line = format!("{}\n", "0123456789".repeat(9) + "012345678");
    assert_eq!(line.len(), 100);
    {
        let mut f = BufWriter::new(File::create(&path).unwrap());
        for _ in 0..1_000_000 {
            f.write_all(line.as_bytes()).unwrap();
        }
        f.flush().unwrap();
    }
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    let handle = load(&path, Eol::Lf, move |r| {
        tx.send(r.map(|l| l.buffer.line_count())).unwrap();
    })
    .unwrap();
    let call = start.elapsed();
    // Wait for the worker before asserting, so a failure does not leak the 100 MB temp file.
    let lines = rx.recv_timeout(Duration::from_secs(300));
    handle.join().unwrap();
    assert!(call < Duration::from_millis(5), "start call took {call:?}");
    assert_eq!(lines.unwrap().unwrap(), 1_000_001);
}

// spec: text-buffer/version-ids-and-dirty-state
#[test]
fn file_loaded_then_edit_and_undo_is_not_dirty() {
    let dir = TempDir::new("dirty1");
    let path = dir.path("f.txt");
    std::fs::write(&path, "abc").unwrap();
    let mut d = load_doc(&path);
    let (v, alt) = (d.version_id(), d.alternative_version_id());
    assert!(!d.is_dirty());
    d.type_text("x");
    assert!(d.is_dirty());
    d.undo();
    assert!(d.version_id() > v);
    assert_eq!(d.alternative_version_id(), alt);
    assert!(!d.is_dirty());
}

// spec: text-buffer/version-ids-and-dirty-state
#[test]
fn file_save_records_a_new_clean_state() {
    let dir = TempDir::new("dirty2");
    let path = dir.path("f.txt");
    std::fs::write(&path, "").unwrap();
    let mut d = load_doc(&path);
    d.type_text("x");
    let report = save_doc(&mut d, &path);
    d.mark_saved_version(report.alt_version_id);
    assert!(!d.is_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), b"x");
    d.type_text("y");
    d.undo();
    assert!(!d.is_dirty());
    d.undo();
    assert!(d.is_dirty());
}

// spec: text-buffer/version-ids-and-dirty-state
#[test]
fn edits_during_a_save_keep_the_document_dirty() {
    let dir = TempDir::new("dirty3");
    let path = dir.path("f.txt");
    let mut d = Document::from_text("", Eol::Lf);
    d.type_text("x");
    let snapshot = d.snapshot();
    // The user keeps typing while the save is in flight.
    d.type_text("y");
    let report = save_blocking(&snapshot, &path).unwrap();
    d.mark_saved_version(report.alt_version_id);
    assert_eq!(std::fs::read(&path).unwrap(), b"x");
    assert!(d.is_dirty());
}

// spec: text-buffer/version-ids-and-dirty-state
#[test]
fn editing_during_an_async_save_keeps_the_saved_state_reachable() {
    let dir = TempDir::new("dirty4");
    let path = dir.path("f.txt");
    let mut d = Document::from_text("", Eol::Lf);
    d.type_text("x");
    let (tx, rx) = mpsc::channel();
    save(d.snapshot(), &path, move |r| tx.send(r).unwrap()).unwrap();
    d.type_text("y");
    let report = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    d.mark_saved_version(report.alt_version_id);
    assert!(d.is_dirty());
    d.undo();
    assert_eq!(d.text(), "x");
    assert!(!d.is_dirty());
}
