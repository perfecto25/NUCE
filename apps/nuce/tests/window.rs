//! Window scenario tests. They launch the real `nuce` binary.
//!
//! On Linux each test starts its own private `Xvfb` (ignoring any ambient `DISPLAY`, so a
//! developer's real session is never touched) and kills it on drop. If `Xvfb` is not installed
//! the tests print a notice and skip, except when `CI` is set, where they fail. On macOS and
//! Windows only the display-independent smoke test runs, using the desktop session.
//!
//! Synchronization uses the `NUCE_TEST_REPORT=1` hook of `nuce-platform` (stdout lines); on
//! Linux the facts themselves (title, geometry, hints) are read back from the X server.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use x11 as server;

#[cfg(not(target_os = "linux"))]
mod server {
    pub struct Server;
    impl Server {
        // Same signature as the Linux Xvfb server, where `None` means "skip".
        #[allow(clippy::unnecessary_wraps)]
        pub fn start() -> Option<Server> {
            Some(Server)
        }
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    /// A private Xvfb instance, killed on drop.
    pub struct Server {
        child: Child,
        pub display: String,
    }

    impl Server {
        /// `None` means "skip" (Xvfb missing outside CI).
        pub fn start() -> Option<Server> {
            let spawned = Command::new("Xvfb")
                .args([
                    "-displayfd",
                    "1",
                    "-screen",
                    "0",
                    "1920x1080x24",
                    "-nolisten",
                    "tcp",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            let mut child = match spawned {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    assert!(
                        std::env::var_os("CI").is_none(),
                        "Xvfb not found but CI is set; install xvfb"
                    );
                    eprintln!("skipping: Xvfb not found");
                    return None;
                }
                Err(e) => panic!("spawn Xvfb: {e}"),
            };
            // Xvfb writes the chosen display number to fd 1 once it is ready.
            let mut line = String::new();
            BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut line)
                .expect("read display number");
            let n = line.trim();
            assert!(!n.is_empty(), "Xvfb exited before reporting a display");
            Some(Server {
                child,
                display: format!(":{n}"),
            })
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

struct Nuce {
    child: Child,
    lines: Receiver<String>,
    stderr: Option<thread::JoinHandle<String>>,
    shown_line: String,
    /// Every report line received so far, in order.
    log: std::cell::RefCell<Vec<String>>,
    scale: f64,
    #[cfg(target_os = "linux")]
    x: x11rb::rust_connection::RustConnection,
    #[cfg(target_os = "linux")]
    root: u32,
    // Declared last so it is dropped after the child is killed (see `Drop`).
    _server: server::Server,
}

impl Drop for Nuce {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Nuce {
    /// Launch nuce and wait until its window is shown. `None` means the test is skipped.
    fn launch(args: &[&str]) -> Option<Self> {
        Self::launch_env(args, &[], true)
    }

    /// Like [`Nuce::launch`] with extra environment variables; with `wait_shown == false` it
    /// returns right away (for runs that are expected to fail before showing a window).
    fn launch_env(args: &[&str], envs: &[(&str, &str)], wait_shown: bool) -> Option<Self> {
        let server = server::Server::start()?;
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_nuce"));
        cmd.args(args)
            .env("NUCE_TEST_REPORT", "1")
            .envs(envs.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Linux only: Xvfb has no DRI3, so a hardware GPU could not present there anyway (and
        // its driver prints probing noise to stderr): the private server always uses the
        // software adapter, as Linux CI does. macOS (Metal has no software adapter) and Windows
        // use the default adapter.
        #[cfg(target_os = "linux")]
        cmd.env("NUCE_TEST_FORCE_SOFTWARE", "1")
            .env("DISPLAY", &server.display)
            .env_remove("WAYLAND_DISPLAY") // force the X11 backend
            .env_remove("XAUTHORITY");
        let mut child = cmd.spawn().expect("spawn nuce");
        let stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let stderr = thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            s
        });
        #[cfg(target_os = "linux")]
        let (x, root) = {
            use x11rb::connection::Connection;
            let (x, screen) = x11rb::connect(Some(&server.display)).expect("connect to Xvfb");
            let root = x.setup().roots[screen].root;
            (x, root)
        };
        let mut me = Nuce {
            child,
            lines,
            stderr: Some(stderr),
            shown_line: String::new(),
            log: std::cell::RefCell::new(Vec::new()),
            scale: 1.0,
            #[cfg(target_os = "linux")]
            x,
            #[cfg(target_os = "linux")]
            root,
            _server: server,
        };
        if wait_shown {
            me.shown_line = me.wait_line("shown ");
            me.scale = field(&me.shown_line, "scale=").parse().unwrap();
        }
        Some(me)
    }

    /// Everything known about the child, for failure messages: exit status (if it exited),
    /// the report/stdout lines seen so far and, once it has exited, its full stderr.
    fn diagnostics(&mut self) -> String {
        // Give the reader threads a moment to deliver what the child printed before dying.
        thread::sleep(Duration::from_millis(200));
        while let Ok(l) = self.lines.try_recv() {
            self.log.borrow_mut().push(l);
        }
        let status = match self.child.try_wait() {
            Ok(Some(s)) => format!("exited: {s}"),
            Ok(None) => "still running".to_owned(),
            Err(e) => format!("status unavailable: {e}"),
        };
        let exited = matches!(self.child.try_wait(), Ok(Some(_)));
        if !exited {
            // Stderr only ends at exit; kill so it can be read in full.
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        let stderr = self
            .stderr
            .take()
            .map_or_else(String::new, |h| h.join().unwrap_or_default());
        format!(
            "child {status}\nstdout lines so far: {:#?}\nstderr:\n{stderr}",
            self.log.borrow()
        )
    }

    fn wait_line(&mut self, prefix: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(l) => {
                    self.log.borrow_mut().push(l.clone());
                    if l.starts_with(prefix) {
                        return l;
                    }
                }
                Err(e) => {
                    let d = self.diagnostics();
                    panic!("waiting for a `{prefix}` line: {e}\n{d}");
                }
            }
        }
    }

    /// Consume report lines until none starting with `prefix` arrives for `quiet`; returns how
    /// many lines were seen. Used to let startup activity settle.
    #[cfg(target_os = "linux")]
    fn count_lines(&self, prefix: &str, window: Duration) -> usize {
        let deadline = Instant::now() + window;
        let mut n = 0;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(l) => {
                    if l.starts_with(prefix) {
                        n += 1;
                    }
                    self.log.borrow_mut().push(l);
                }
                Err(_) => return n,
            }
        }
    }

    /// Wait until no `frame ` line has appeared for a second (startup activity such as the
    /// lazy font discovery redraw has finished).
    #[cfg(target_os = "linux")]
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.count_lines("frame ", Duration::from_secs(1)) > 0 {
            if Instant::now() >= deadline {
                let d = self.diagnostics();
                panic!("frames never settled\n{d}");
            }
        }
        // Startup is the first frame plus at most a resize/scale event or two; in particular no
        // deferred font-discovery redraw.
        let frames = self
            .log
            .borrow()
            .iter()
            .filter(|l| l.starts_with("frame "))
            .count();
        assert!(frames <= 3, "{frames} frames during startup");
    }

    /// Like [`Nuce::finish`] but returns (exit code, all stdout lines) and stderr.
    fn finish_keeping_log(self, limit: Duration) -> ((Option<i32>, Vec<String>), String) {
        let start = Instant::now();
        let mut me = self;
        let status = loop {
            if let Some(s) = me.child.try_wait().unwrap() {
                break s;
            }
            if start.elapsed() > limit {
                let d = me.diagnostics();
                panic!("nuce did not exit within {limit:?}\n{d}");
            }
            thread::sleep(Duration::from_millis(5));
        };
        let stderr = me.stderr.take().unwrap().join().unwrap();
        // The reader thread ends at EOF; give it a moment to flush the channel.
        thread::sleep(Duration::from_millis(100));
        while let Ok(l) = me.lines.try_recv() {
            me.log.borrow_mut().push(l);
        }
        let log = me.log.borrow().clone();
        ((status.code(), log), stderr)
    }

    /// Wait for exit; returns (exit code, stderr, elapsed).
    #[cfg(target_os = "linux")]
    fn finish(mut self, limit: Duration) -> (Option<i32>, String, Duration) {
        let start = Instant::now();
        let status = loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                break s;
            }
            if start.elapsed() > limit {
                let d = self.diagnostics();
                panic!("nuce did not exit within {limit:?}\n{d}");
            }
            thread::sleep(Duration::from_millis(5));
        };
        let elapsed = start.elapsed();
        let stderr = self.stderr.take().unwrap().join().unwrap();
        (status.code(), stderr, elapsed)
    }
}

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let rest = &line[line.find(key).unwrap_or_else(|| panic!("{key} in {line}")) + key.len()..];
    rest.split(' ').next().unwrap()
}

/// Everything after `key` up to the end of the line.
fn field_rest<'a>(line: &'a str, key: &str) -> &'a str {
    &line[line.find(key).unwrap_or_else(|| panic!("{key} in {line}")) + key.len()..]
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // test sizes are small and positive
fn physical(logical: u32, scale: f64) -> u32 {
    (f64::from(logical) * scale).round() as u32
}

// Cross-platform: proves the hidden-until-first-redraw logic actually shows the window.
// spec: platform/native-main-window
#[test]
fn window_is_shown_with_default_inner_size() {
    let Some(n) = Nuce::launch(&[]) else { return };
    let want = format!("{}x{}", physical(1200, n.scale), physical(800, n.scale));
    assert_eq!(
        field(&n.shown_line, "inner_size="),
        want,
        "{}",
        n.shown_line
    );
    assert!(
        n.shown_line.starts_with("shown title=Nuce "),
        "{}",
        n.shown_line
    );
}

// spec: performance/startup-measurement-mode
#[test]
fn measure_startup_prints_four_lines_and_exits_zero() {
    // Report hook off, so stdout holds only the measurement output.
    let Some(mut n) = Nuce::launch_env(&["--measure-startup"], &[("NUCE_TEST_REPORT", "0")], false)
    else {
        return;
    };
    n.wait_line("adapter=");
    let (code, stderr) = n.finish_keeping_log(Duration::from_secs(15));
    assert_eq!(code.0, Some(0), "stderr: {stderr}");
    let lines = code.1;
    let one = |re: &dyn Fn(&str) -> bool| lines.iter().filter(|l| re(l)).count();
    let digits = |l: &str, key: &str| {
        l.strip_prefix(key)
            .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            .map(|v| v.parse::<u64>().unwrap())
    };
    assert_eq!(
        one(&|l| digits(l, "first_frame_ms=").is_some()),
        1,
        "{lines:?}"
    );
    assert_eq!(
        one(&|l| digits(l, "gpu_init_ms=").is_some()),
        1,
        "{lines:?}"
    );
    assert_eq!(one(&|l| digits(l, "app_ms=").is_some()), 1, "{lines:?}");
    assert_eq!(
        one(&|l| l == "adapter=hardware" || l == "adapter=software"),
        1,
        "{lines:?}"
    );
    assert_eq!(lines.len(), 4, "unexpected extra stdout: {lines:?}");
    let get = |key: &str| {
        lines
            .iter()
            .find_map(|l| digits(l, key))
            .unwrap_or_else(|| panic!("{key} in {lines:?}"))
    };
    assert_eq!(
        get("app_ms="),
        get("first_frame_ms=") - get("gpu_init_ms="),
        "{lines:?}"
    );
    // On Linux the harness forces the software adapter (private Xvfb); elsewhere either kind
    // is acceptable (the regex checks above already cover the format).
    #[cfg(target_os = "linux")]
    assert!(lines.contains(&"adapter=software".to_owned()), "{lines:?}");
}

/// A fresh file under the cargo target directory (never /tmp).
fn temp_file(name: &str, contents: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("open-file-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.txt");
    std::fs::write(&path, contents).unwrap();
    path
}

// spec: platform/opening-a-file-from-the-command-line
#[test]
fn file_argument_is_shown_with_line_numbers_and_a_cursor_after_loading() {
    let path = temp_file("shown", "alpha\nbeta\ngamma");
    let Some(mut n) = Nuce::launch(&[path.to_str().unwrap()]) else {
        return;
    };
    // The first frame does not wait for the load; a later one shows the three lines.
    let line = n.wait_line("editor lines=3 ");
    let texts: Vec<&str> = field_rest(&line, "texts=").split('|').collect();
    for want in ["1", "2", "3", "alpha", "beta", "gamma"] {
        assert!(texts.contains(&want), "{want} in {line}");
    }
    assert_eq!(field(&line, "cursor="), "1:1", "{line}");
    assert!(
        n.shown_line.starts_with("shown title=notes.txt - Nuce "),
        "{}",
        n.shown_line
    );
}

// spec: platform/opening-a-file-from-the-command-line
#[cfg(unix)]
#[test]
fn unreadable_file_reports_an_error_and_keeps_the_window_open() {
    use std::os::unix::fs::PermissionsExt;
    let path = temp_file("unreadable", "secret");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&path).is_ok() {
        eprintln!("skipping: permissions are not enforced (running as root?)");
        return;
    }
    let Some(mut n) = Nuce::launch(&[path.to_str().unwrap()]) else {
        return;
    };
    // Let the worker fail and the loop settle.
    thread::sleep(Duration::from_millis(500));
    let d = n.diagnostics();
    assert!(d.contains("still running"), "{d}");
    assert!(
        d.contains("nuce: error:") && d.contains(path.to_str().unwrap()),
        "{d}"
    );
    assert!(!d.contains("panicked"), "{d}");
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask, MapState,
        Window,
    };

    /// `PMinSize` flag in `WM_NORMAL_HINTS`.
    const P_MIN_SIZE: u32 = 1 << 4;

    impl Nuce {
        fn atom(&self, name: &str) -> u32 {
            self.x
                .intern_atom(false, name.as_bytes())
                .unwrap()
                .reply()
                .unwrap()
                .atom
        }

        /// Whether `w` is owned by the child; any X error (e.g. the window vanished) means no.
        fn owned(&self, w: Window, pid_atom: u32) -> bool {
            self.x
                .get_property(false, w, pid_atom, AtomEnum::CARDINAL, 0, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|p| p.value32().and_then(|mut v| v.next()))
                == Some(self.child.id())
        }

        /// All top-level windows of the child (via `_NET_WM_PID`).
        fn windows(&self) -> Vec<Window> {
            let pid_atom = self.atom("_NET_WM_PID");
            let Some(tree) = self
                .x
                .query_tree(self.root)
                .ok()
                .and_then(|c| c.reply().ok())
            else {
                return vec![];
            };
            tree.children
                .into_iter()
                .filter(|&w| self.owned(w, pid_atom))
                .collect()
        }

        /// The child's window, retrying for a short bounded time.
        fn window(&mut self) -> Window {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(&w) = self.windows().first() {
                    return w;
                }
                if Instant::now() >= deadline {
                    let d = self.diagnostics();
                    panic!("no window for pid {}\n{d}", self.child.id());
                }
                thread::sleep(Duration::from_millis(10));
            }
        }

        fn title(&self, w: Window) -> String {
            let p = self
                .x
                .get_property(
                    false,
                    w,
                    self.atom("_NET_WM_NAME"),
                    self.atom("UTF8_STRING"),
                    0,
                    1024,
                )
                .unwrap()
                .reply()
                .unwrap();
            String::from_utf8(p.value).unwrap()
        }

        /// Physical inner size.
        fn size(&self, w: Window) -> (u32, u32) {
            let g = self.x.get_geometry(w).unwrap().reply().unwrap();
            (u32::from(g.width), u32::from(g.height))
        }

        fn wait_viewable(&mut self, w: Window) {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let state = self
                    .x
                    .get_window_attributes(w)
                    .unwrap()
                    .reply()
                    .unwrap()
                    .map_state;
                if state == MapState::VIEWABLE {
                    return;
                }
                if Instant::now() >= deadline {
                    let d = self.diagnostics();
                    panic!("window never became viewable\n{d}");
                }
                thread::sleep(Duration::from_millis(10));
            }
        }

        /// Send a real `WM_DELETE_WINDOW` close request, as a window manager would.
        fn close(&self, w: Window) {
            let ev = ClientMessageEvent::new(
                32,
                w,
                self.atom("WM_PROTOCOLS"),
                [self.atom("WM_DELETE_WINDOW"), 0, 0, 0, 0],
            );
            self.x
                .send_event(false, w, EventMask::NO_EVENT, ev)
                .unwrap();
            self.x.flush().unwrap();
        }
    }

    // spec: platform/native-main-window
    #[test]
    fn window_opens_with_default_geometry() {
        let Some(mut n) = Nuce::launch(&[]) else {
            return;
        };
        let w = n.window();
        assert_eq!(n.title(w), "Nuce");
        assert_eq!(n.size(w), (physical(1200, n.scale), physical(800, n.scale)));
        n.wait_viewable(w);
        assert_eq!(n.windows().len(), 1, "exactly one window");
        n.close(w);
        let (code, _, _) = n.finish(Duration::from_secs(5));
        assert_eq!(code, Some(0));
    }

    // spec: platform/native-main-window
    #[test]
    fn minimum_size_is_declared_to_the_window_manager() {
        // Xvfb has no window manager, so enforcement itself cannot be observed here; on X11 the
        // minimum is enforced by the WM from WM_NORMAL_HINTS, which is what is asserted.
        let Some(mut n) = Nuce::launch(&[]) else {
            return;
        };
        let w = n.window();
        let p =
            n.x.get_property(
                false,
                w,
                AtomEnum::WM_NORMAL_HINTS,
                AtomEnum::WM_SIZE_HINTS,
                0,
                18,
            )
            .unwrap()
            .reply()
            .unwrap();
        let v: Vec<u32> = p.value32().expect("WM_NORMAL_HINTS").collect();
        assert_ne!(v[0] & P_MIN_SIZE, 0, "PMinSize flag not set: {v:?}");
        assert_eq!(
            (v[5], v[6]),
            (physical(400, n.scale), physical(270, n.scale)),
            "min size hint"
        );
        n.close(w);
        let _ = n.finish(Duration::from_secs(5));
    }

    // spec: platform/window-title-reflects-opened-folder
    #[test]
    fn folder_argument_sets_title() {
        let base = std::env::temp_dir().join(format!("nuce-it-{}", std::process::id()));
        let dir = base.join("demo");
        std::fs::create_dir_all(&dir).unwrap();
        let result = Nuce::launch(&[dir.to_str().unwrap()]).map(|mut n| {
            let w = n.window();
            let title = n.title(w);
            n.close(w);
            (title, n.finish(Duration::from_secs(5)))
        });
        std::fs::remove_dir_all(&base).unwrap();
        let Some((title, (code, stderr, _))) = result else {
            return;
        };
        assert_eq!(title, "demo - Nuce");
        assert_eq!(code, Some(0));
        assert_eq!(stderr, "");
    }

    // spec: platform/window-title-reflects-opened-folder
    #[test]
    fn nonexistent_path_warns_on_stderr_and_opens_default_title() {
        let Some(mut n) = Nuce::launch(&["/does/not/exist"]) else {
            return;
        };
        let w = n.window();
        assert_eq!(n.title(w), "Nuce");
        n.close(w);
        let (code, stderr, _) = n.finish(Duration::from_secs(5));
        assert_eq!(code, Some(0));
        assert!(stderr.contains("/does/not/exist"), "{stderr}");
    }

    // spec: platform/clean-shutdown
    #[test]
    fn close_request_exits_zero_quickly_with_empty_stderr() {
        let Some(mut n) = Nuce::launch(&[]) else {
            return;
        };
        let w = n.window();
        n.close(w);
        let (code, stderr, elapsed) = n.finish(Duration::from_secs(5));
        assert_eq!(code, Some(0));
        assert_eq!(stderr, "");
        assert!(elapsed < Duration::from_millis(500), "took {elapsed:?}");
    }

    // spec: platform/resize-keeps-content-correct
    #[test]
    fn resize_requests_redraw_at_new_size() {
        let Some(mut n) = Nuce::launch(&[]) else {
            return;
        };
        let w = n.window();
        let (pw, ph) = (physical(900, n.scale), physical(600, n.scale));
        n.x.configure_window(w, &ConfigureWindowAux::new().width(pw).height(ph))
            .unwrap();
        n.x.flush().unwrap();
        // A redraw must be reported at exactly the new physical size (wait_line is bounded).
        let want = format!("size={pw}x{ph} ");
        while !n.wait_line("redraw ").contains(&want) {}
        n.close(w);
        let _ = n.finish(Duration::from_secs(5));
    }

    // spec: platform/resize-keeps-content-correct
    #[test]
    fn next_presented_frame_matches_new_surface_size() {
        let Some(mut n) = Nuce::launch(&[]) else {
            return;
        };
        n.settle();
        let w = n.window();
        let (pw, ph) = (physical(900, n.scale), physical(600, n.scale));
        n.x.configure_window(w, &ConfigureWindowAux::new().width(pw).height(ph))
            .unwrap();
        n.x.flush().unwrap();
        // `frame` lines report the size of the texture that was actually presented; the very
        // first frame after the resize must already have the new size.
        let frame = n.wait_line("frame ");
        assert!(frame.contains(&format!("size={pw}x{ph}")), "{frame}");
        n.close(w);
        let _ = n.finish(Duration::from_secs(5));
    }

    // spec: rendering/on-demand-redraw
    #[test]
    fn idle_window_renders_no_frames() {
        let Some(mut n) = Nuce::launch(&[]) else {
            return;
        };
        n.settle();
        let frames = n.count_lines("frame ", Duration::from_secs(2));
        assert_eq!(frames, 0, "frames rendered while idle");
        let w = n.window();
        n.close(w);
        let _ = n.finish(Duration::from_secs(5));
    }

    // spec: rendering/gpu-fallback
    #[test]
    fn software_adapter_opens_and_renders() {
        let Some(mut n) = Nuce::launch_env(&[], &[("NUCE_TEST_FORCE_SOFTWARE", "1")], true) else {
            return;
        };
        let log = n.log.borrow().clone();
        assert!(
            log.iter()
                .any(|l| l.starts_with("adapter ") && l.contains("kind=Software")),
            "{log:?}"
        );
        n.settle();
        // The window is shown (viewable) after the first frame was presented on the software
        // adapter, and closes cleanly.
        let w = n.window();
        n.wait_viewable(w);
        n.close(w);
        let (code, stderr, _) = n.finish(Duration::from_secs(5));
        assert_eq!(code, Some(0));
        assert_eq!(stderr, "");
    }

    // spec: rendering/default-fonts-without-a-full-font-scan
    #[test]
    fn startup_resolves_default_fonts_without_a_full_scan() {
        // With the platform lookup forced to fail the bundled Droid Sans Mono is used and no
        // system enumeration happens before (or after) the first frame.
        let Some(mut n) = Nuce::launch_env(&[], &[("NUCE_TEST_FONT_LOOKUP_FAIL", "1")], true)
        else {
            return;
        };
        n.settle();
        let log = n.log.borrow().clone();
        let fonts = log
            .iter()
            .find(|l| l.starts_with("fonts "))
            .unwrap_or_else(|| panic!("no fonts line in {log:?}"));
        assert!(fonts.contains("monospace=Bundled"), "{fonts}");
        assert!(fonts.contains("ui=Bundled"), "{fonts}");
        assert!(fonts.contains("full_enumeration=false"), "{fonts}");
        let w = n.window();
        n.close(w);
        let _ = n.finish(Duration::from_secs(5));
    }

    // spec: rendering/gpu-fallback
    #[test]
    fn no_adapter_exits_one_with_message() {
        let Some(n) = Nuce::launch_env(&[], &[("NUCE_TEST_NO_ADAPTER", "1")], false) else {
            return;
        };
        let (code, stderr, _) = n.finish(Duration::from_secs(10));
        assert_eq!(code, Some(1));
        assert!(
            stderr.contains("no compatible graphics adapter"),
            "{stderr}"
        );
        assert!(!stderr.contains("panicked"), "{stderr}");
    }
}
