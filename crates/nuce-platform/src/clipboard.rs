//! System clipboard (plain text) on a dedicated, lazily started thread.
//!
//! The thread owns the `arboard::Clipboard` and starts on first use, so it costs nothing at
//! startup. [`write`] and [`read`] only enqueue a request and return immediately. A read that is
//! not answered within [`READ_TIMEOUT`] reports `None` and its late answer is dropped.

use std::sync::OnceLock;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

/// How long a read may take before it reports "no text available".
pub const READ_TIMEOUT: Duration = Duration::from_secs(1);

type ReadCallback = Box<dyn FnOnce(Option<String>) + Send + 'static>;

enum Request {
    Write(String),
    Read(ReadCallback),
}

static WORKER: OnceLock<Sender<Request>> = OnceLock::new();

fn worker() -> &'static Sender<Request> {
    WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Request>();
        let spawned = thread::Builder::new()
            .name("nuce-clipboard".into())
            .spawn(move || {
                let mut state = State::default();
                while let Ok(req) = rx.recv() {
                    state.handle(req);
                }
            });
        if let Err(e) = spawned {
            eprintln!("nuce: failed to start clipboard thread: {e}");
        }
        tx
    })
}

#[derive(Default)]
struct State {
    clipboard: Option<arboard::Clipboard>,
    init_error_reported: bool,
}

impl State {
    /// The clipboard handle, creating it when missing (retried before every request; the init
    /// error is printed only once).
    fn clipboard(&mut self) -> Option<arboard::Clipboard> {
        if self.clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(c) => self.clipboard = Some(c),
                Err(e) => {
                    if !self.init_error_reported {
                        self.init_error_reported = true;
                        eprintln!("nuce: clipboard unavailable: {e}");
                    }
                }
            }
        }
        self.clipboard.take()
    }

    fn handle(&mut self, req: Request) {
        match req {
            Request::Write(text) => {
                if let Some(mut c) = self.clipboard() {
                    if let Err(e) = c.set_text(text) {
                        eprintln!("nuce: clipboard write failed: {e}");
                    }
                    self.clipboard = Some(c);
                }
            }
            Request::Read(callback) => {
                let Some(mut c) = self.clipboard() else {
                    callback(None);
                    return;
                };
                // arboard's get_text can block on an unresponsive selection owner, so it runs
                // on a short-lived helper thread that owns the handle meanwhile and hands it
                // back with the answer. On timeout the handle stays with the helper (a late
                // answer is dropped) and a fresh one is created for the next request.
                let (tx, rx) = mpsc::channel();
                let spawned = thread::Builder::new()
                    .name("nuce-clipboard-read".into())
                    .spawn(move || {
                        let text = c.get_text().ok();
                        let _ = tx.send((c, text));
                    });
                if spawned.is_err() {
                    // The closure (and the handle) was dropped; a new one is made next time.
                    callback(None);
                    return;
                }
                match rx.recv_timeout(READ_TIMEOUT) {
                    Ok((c, text)) => {
                        self.clipboard = Some(c);
                        callback(text);
                    }
                    Err(_) => callback(None),
                }
            }
        }
    }
}

fn send(req: Request) {
    // The worker thread may be gone (failed spawn): a read still gets its answer.
    if let Err(mpsc::SendError(Request::Read(callback))) = worker().send(req) {
        callback(None);
    }
}

/// Replace the clipboard text. Returns immediately; the write happens on the clipboard thread.
pub fn write(text: String) {
    send(Request::Write(text));
}

/// Read the clipboard text. Returns immediately; `callback` runs on the clipboard thread with
/// the text, or `None` when there is no text or no answer within [`READ_TIMEOUT`].
pub fn read(callback: impl FnOnce(Option<String>) + Send + 'static) {
    send(Request::Read(Box::new(callback)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn display_available() -> bool {
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            return true;
        }
        std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some()
    }

    // spec: platform/system-clipboard
    #[test]
    fn write_then_read_round_trips() {
        if !display_available() || arboard::Clipboard::new().is_err() {
            eprintln!("skipping clipboard round trip: no display or clipboard available");
            return;
        }
        let text = "héllo\nwörld";
        write(text.to_owned());
        let (tx, rx) = mpsc::channel();
        read(move |t| {
            let _ = tx.send(t);
        });
        let got = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("callback ran");
        assert_eq!(got.as_deref(), Some(text));
    }

    // spec: platform/system-clipboard
    #[test]
    fn read_start_does_not_block_the_caller() {
        let (tx, rx) = mpsc::channel();
        // Warm the thread so only the enqueue cost is measured.
        read(|_| {});
        let start = Instant::now();
        read(move |t| {
            let _ = tx.send(t);
        });
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_millis(1), "start took {elapsed:?}");
        // The result still arrives through the callback (None without a clipboard).
        rx.recv_timeout(Duration::from_secs(5))
            .expect("callback ran");
    }
}
