//! Background file loading and saving. Each operation runs on its own short-lived thread and
//! delivers its result to a completion callback on that thread; callers bridge to their own
//! event loop.

use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use crate::buffer::{BufferSnapshot, TextBuffer};
use crate::codec::Eol;

/// A finished load: the decoded, normalized buffer.
#[derive(Clone, Debug)]
pub struct LoadedDocument {
    pub path: PathBuf,
    pub buffer: TextBuffer,
}

/// A saveable snapshot: the buffer text plus the alternative version id it was taken at.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub buffer: BufferSnapshot,
    pub alt_version_id: u64,
}

/// Result of a successful save: pass `alt_version_id` to `Document::mark_saved_version`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveReport {
    pub path: PathBuf,
    pub alt_version_id: u64,
    /// Bytes written (including the BOM).
    pub bytes_written: u64,
}

macro_rules! io_error {
    ($name:ident, $verb:literal) => {
        /// An I/O failure that names the path.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name {
            pub path: PathBuf,
            pub kind: io::ErrorKind,
            pub message: String,
        }

        impl $name {
            fn new(path: &Path, e: &io::Error) -> Self {
                Self {
                    path: path.to_path_buf(),
                    kind: e.kind(),
                    message: e.to_string(),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(
                    f,
                    concat!("cannot ", $verb, " {}: {} ({:?})"),
                    self.path.display(),
                    self.message,
                    self.kind
                )
            }
        }

        impl std::error::Error for $name {}
    };
}

io_error!(LoadError, "load");
io_error!(SaveError, "save");

/// Reads and decodes a file on the calling thread (`load` runs this on a worker).
pub fn load_blocking(path: &Path, default_eol: Eol) -> Result<LoadedDocument, LoadError> {
    let bytes = std::fs::read(path).map_err(|e| LoadError::new(path, &e))?;
    Ok(LoadedDocument {
        path: path.to_path_buf(),
        buffer: TextBuffer::from_vec(bytes, default_eol),
    })
}

/// Writes a snapshot in place (truncate and write) on the calling thread.
pub fn save_blocking(snapshot: &Snapshot, path: &Path) -> Result<SaveReport, SaveError> {
    let write = || -> io::Result<u64> {
        let file = File::create(path)?;
        let mut out = CountingWriter {
            inner: BufWriter::with_capacity(256 * 1024, file),
            count: 0,
        };
        snapshot.buffer.write_to(&mut out)?;
        out.inner.flush()?;
        Ok(out.count)
    };
    let bytes_written = write().map_err(|e| SaveError::new(path, &e))?;
    Ok(SaveReport {
        path: path.to_path_buf(),
        alt_version_id: snapshot.alt_version_id,
        bytes_written,
    })
}

struct CountingWriter<W: Write> {
    inner: W,
    count: u64,
}

impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.count += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Starts loading `path` on a worker thread and returns immediately. `on_done` runs on the
/// worker with the buffer or an error naming the path. The handle may be dropped or joined.
/// If the thread cannot be spawned, returns an error naming the path and `on_done` is not
/// called.
pub fn load<F>(
    path: impl Into<PathBuf>,
    default_eol: Eol,
    on_done: F,
) -> Result<JoinHandle<()>, LoadError>
where
    F: FnOnce(Result<LoadedDocument, LoadError>) + Send + 'static,
{
    let path = path.into();
    let for_error = path.clone();
    thread::Builder::new()
        .name("nuce-text-load".into())
        .spawn(move || on_done(load_blocking(&path, default_eol)))
        .map_err(|e| LoadError::new(&for_error, &e))
}

/// Starts saving `snapshot` to `path` on a worker thread and returns immediately. If the thread
/// cannot be spawned, returns an error naming the path and `on_done` is not called.
pub fn save<F>(
    snapshot: Snapshot,
    path: impl Into<PathBuf>,
    on_done: F,
) -> Result<JoinHandle<()>, SaveError>
where
    F: FnOnce(Result<SaveReport, SaveError>) + Send + 'static,
{
    let path = path.into();
    let for_error = path.clone();
    thread::Builder::new()
        .name("nuce-text-save".into())
        .spawn(move || on_done(save_blocking(&snapshot, &path)))
        .map_err(|e| SaveError::new(&for_error, &e))
}

#[cfg(test)]
mod tests;
