//! The main window and its event loop.
//!
//! The window is created hidden and shown right after the first [`App::on_redraw`] returns
//! [`FramePresented::Presented`], so the user normally never sees an unpainted window. The first
//! frame is driven directly by the platform right after the window is created (and after
//! [`App::on_window_created`]), not through `RedrawRequested`: some platforms (Windows) never
//! deliver a redraw event to a window that was never shown. Later redraws happen on demand only;
//! the loop uses `ControlFlow::Wait` and never polls. The triggers are:
//!
//! * the direct first frame when the window is created, with up to [`MAX_CONSECUTIVE_SKIPS`]
//!   immediate retries while the app returns [`FramePresented::Skipped`]. These retries run
//!   synchronously on the UI thread while the window is still hidden, so at startup they can
//!   block it for up to roughly `MAX_CONSECUTIVE_SKIPS + 1` times the app's per-frame acquire
//!   timeout;
//! * a resize;
//! * a scale-factor change;
//! * a [`Waker::wake`] from any thread (for example a worker that finished loading);
//! * `Occluded(false)`, the window becoming visible again;
//! * a bounded retry (at most [`MAX_CONSECUTIVE_SKIPS`] in a row) after the app returned
//!   [`FramePresented::Skipped`] from a `RedrawRequested` frame while the window was still
//!   hidden. Since the first frame is driven synchronously this branch is only defensive.
//!
//! Trade-off: when an app cannot paint because the window is occluded (macOS Metal reports
//! that for a still-hidden window) it returns `Presented` anyway so the window is shown; that
//! window can then appear briefly unpainted and is painted on `Occluded(false)`. Likewise, if
//! the skip cap is reached while the window is hidden, the window is shown anyway rather than
//! staying hidden indefinitely.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
pub use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::WindowId;

pub use winit::window::Window;

use crate::cli::Args;
use crate::input::{self, InputEvent};

/// Application name used in window titles.
pub const APP_NAME: &str = "Nuce";
/// Default inner size, logical pixels (VS Code default).
pub const DEFAULT_SIZE: (u32, u32) = (1200, 800);
/// Minimum inner size, logical pixels (VS Code minimum).
pub const MIN_SIZE: (u32, u32) = (400, 270);

/// Result of an [`App::on_redraw`] call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramePresented {
    /// A frame for the given size/scale was presented (or there is nothing to present yet).
    Presented,
    /// Nothing was presented right now but a retry is expected to work. While the window is
    /// still hidden the platform retries immediately (synchronously for the first frame), at
    /// most [`MAX_CONSECUTIVE_SKIPS`] times in a row; after that it shows the window anyway and waits for the next event (resize,
    /// wake-up, visibility change) instead of spinning.
    Skipped,
}

/// How many consecutive [`FramePresented::Skipped`] results are retried before the platform
/// stops re-requesting redraws until another event arrives.
pub const MAX_CONSECUTIVE_SKIPS: u32 = 8;

/// Counts consecutive skipped frames while the window is hidden.
#[derive(Debug, Default)]
pub(crate) struct SkipBackoff {
    skips: u32,
}

impl SkipBackoff {
    /// Record a skipped frame; returns whether to request another redraw immediately.
    pub(crate) fn skipped(&mut self) -> bool {
        self.skips += 1;
        self.skips <= MAX_CONSECUTIVE_SKIPS
    }

    /// Any other event (or a presented frame) resets the count.
    pub(crate) fn reset(&mut self) {
        self.skips = 0;
    }
}

/// Wakes the event loop from any thread so the window redraws. It does nothing (instead of
/// panicking, as `Window::request_redraw` can) once the event loop has exited.
#[derive(Clone)]
pub struct Waker(EventLoopProxy<UserEvent>);

impl Waker {
    /// Ask for a redraw of the window.
    pub fn wake(&self) {
        let _ = self.0.send_event(UserEvent::Redraw);
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum UserEvent {
    Redraw,
}

/// Mouse cursor icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorIcon {
    /// The default arrow.
    #[default]
    Default,
    /// The text (I-beam) cursor.
    Text,
}

impl From<CursorIcon> for winit::window::CursorIcon {
    fn from(i: CursorIcon) -> Self {
        match i {
            CursorIcon::Default => winit::window::CursorIcon::Default,
            CursorIcon::Text => winit::window::CursorIcon::Text,
        }
    }
}

/// Remembers the last applied cursor icon so that an unchanged request is not forwarded again.
#[derive(Debug, Default)]
pub struct IconCache {
    applied: Option<CursorIcon>,
}

impl IconCache {
    /// Returns `Some(icon)` when `icon` differs from the last one applied (and records it), or
    /// `None` when nothing needs to be forwarded to the window.
    pub fn update(&mut self, icon: CursorIcon) -> Option<CursorIcon> {
        if self.applied == Some(icon) {
            None
        } else {
            self.applied = Some(icon);
            Some(icon)
        }
    }
}

/// Callbacks from the platform layer into the application. All run on the UI thread.
pub trait App {
    /// The event loop exists; `waker` can be cloned and used from any thread (for example by a
    /// worker that finished loading something) to request a redraw. Called once, before the
    /// window is created.
    fn on_waker(&mut self, _waker: Waker) {}

    /// The window exists (still hidden). The window handle can be given to a renderer.
    fn on_window_created(&mut self, _window: &Arc<Window>) {}

    /// The window was resized or its scale factor changed. `size` is the physical inner size.
    fn on_resized(&mut self, _size: PhysicalSize<u32>, _scale_factor: f64) {}

    /// Redraw at the given physical inner size and scale factor, and present. The first call
    /// is made by the platform directly after [`App::on_window_created`]; later ones come from
    /// redraw events.
    ///
    /// Returning [`FramePresented::Skipped`] while the window is still hidden makes the
    /// platform call this again immediately (synchronously for the first frame, so it can block
    /// the still-hidden UI thread; via a redraw request otherwise), up to
    /// [`MAX_CONSECUTIVE_SKIPS`] times in a row. An app that is not ready yet should return
    /// `Skipped` only briefly (it is not a way to idle).
    fn on_redraw(&mut self, size: PhysicalSize<u32>, scale_factor: f64) -> FramePresented;

    /// Polled after every [`App::on_redraw`]. Returning `true` ends the event loop cleanly (the
    /// window and the app are dropped, and the exit code is success) without showing the
    /// window. Used by `--measure-startup` to exit right after the first presented frame.
    fn exit_requested(&self) -> bool {
        false
    }

    /// Input from the main window. Return `true` to request a redraw.
    fn on_input(&mut self, _event: &InputEvent) -> bool {
        false
    }

    /// The mouse cursor icon wanted right now. Queried after every handled window event; the
    /// platform only forwards it to the window when it changed.
    fn cursor_icon(&self) -> CursorIcon {
        CursorIcon::Default
    }

    /// When the app next needs a redraw without any event (for example a caret blink). The
    /// loop sleeps until then (`ControlFlow::WaitUntil`) and requests a redraw when it passes;
    /// `None` means wait for events only.
    fn next_wakeup(&self) -> Option<Instant> {
        None
    }

    /// The user asked to close the window. The event loop exits right afterwards with code 0.
    fn on_close_requested(&mut self) {}
}

/// Compute the window title and an optional warning for the given path argument.
///
/// An existing directory yields `<dir name> - Nuce`, an existing file `<file name> - Nuce`.
/// Anything else yields `Nuce`, plus a warning naming the path when it does not exist.
pub fn title_for(path: Option<&Path>) -> (String, Option<String>) {
    let Some(path) = path else {
        return (APP_NAME.to_owned(), None);
    };
    if path.is_dir() {
        // Canonicalize so that `.` and `..` resolve to a real directory name.
        let resolved = path.canonicalize().ok();
        let name = resolved.as_deref().unwrap_or(path).file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        (format!("{name} - {APP_NAME}"), None)
    } else if path.is_file() {
        match path.file_name() {
            Some(name) => (format!("{} - {APP_NAME}", name.to_string_lossy()), None),
            None => (APP_NAME.to_owned(), None),
        }
    } else if path.exists() {
        // Neither a directory nor a regular file (device, socket): no warning.
        (APP_NAME.to_owned(), None)
    } else {
        let warning = format!("nuce: warning: {} does not exist", path.display());
        (APP_NAME.to_owned(), Some(warning))
    }
}

struct Handler<A: App> {
    app: A,
    title: String,
    window: Option<Arc<Window>>,
    shown: bool,
    backoff: SkipBackoff,
    /// Test hook: print window facts to stdout (see [`run`]).
    report: bool,
    exit_code: ExitCode,
    modifiers: ModifiersState,
    icons: IconCache,
}

impl<A: App> Handler<A> {
    /// Run one frame. Returns whether the caller should immediately run another one (the app
    /// skipped while the window is still hidden and the retry cap is not reached).
    fn redraw(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let Some(window) = self.window.clone() else {
            return false;
        };
        let size = window.inner_size();
        let scale = window.scale_factor();
        let result = self.app.on_redraw(size, scale);
        if self.report {
            println!("redraw size={}x{} scale={scale}", size.width, size.height);
        }
        if self.app.exit_requested() {
            event_loop.exit();
            return false;
        }
        if self.shown {
            return false;
        }
        if result == FramePresented::Presented {
            self.backoff.reset();
            window.set_visible(true);
            self.shown = true;
            if self.report {
                println!(
                    "shown title={} inner_size={}x{} scale={scale}",
                    self.title, size.width, size.height
                );
            }
        } else if self.backoff.skipped() {
            // Retry right away so the window is not left hidden, but only a bounded number of
            // times in a row.
            return true;
        } else {
            // Cap reached: stop spinning and show the window anyway; it is painted by the next
            // redraw trigger (resize, wake-up, visibility change).
            window.set_visible(true);
            self.shown = true;
            if self.report {
                println!(
                    "shown title={} inner_size={}x{} scale={scale}",
                    self.title, size.width, size.height
                );
            }
        }
        false
    }

    /// The first frame, driven synchronously (not via `RedrawRequested`, which a never-shown
    /// window may not receive), including the bounded skip retries.
    fn first_frame(&mut self, event_loop: &ActiveEventLoop) {
        while self.redraw(event_loop) {}
    }
}

impl<A: App> ApplicationHandler<UserEvent> for Handler<A> {
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: UserEvent) {
        self.backoff.reset();
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(self.title.clone())
            .with_inner_size(LogicalSize::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1))
            .with_min_inner_size(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1))
            .with_visible(false);
        match event_loop.create_window(attrs) {
            Ok(window) => {
                let window = Arc::new(window);
                self.app.on_window_created(&window);
                self.window = Some(window);
                self.first_frame(event_loop);
            }
            Err(e) => {
                eprintln!("nuce: failed to create window: {e}");
                self.exit_code = ExitCode::FAILURE;
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.app.on_close_requested();
                event_loop.exit();
            }
            // Becoming visible again (un-minimized, un-covered) needs a fresh frame.
            WindowEvent::Occluded(false) => {
                self.backoff.reset();
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.backoff.reset();
                if let Some(window) = &self.window {
                    self.app
                        .on_resized(window.inner_size(), window.scale_factor());
                    window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::RedrawRequested => {
                if self.redraw(event_loop)
                    && let Some(window) = &self.window
                {
                    window.request_redraw();
                }
            }
            other => {
                if let Some(window) = self.window.clone()
                    && let Some(ev) =
                        input::translate(&other, window.scale_factor(), self.modifiers)
                    && self.app.on_input(&ev)
                {
                    window.request_redraw();
                }
            }
        }
        if let Some(window) = &self.window
            && let Some(icon) = self.icons.update(self.app.cursor_icon())
        {
            window.set_cursor(winit::window::CursorIcon::from(icon));
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        match self.app.next_wakeup() {
            Some(t) if t <= Instant::now() => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                // The redraw re-evaluates next_wakeup; wait for it (or the next event).
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            Some(t) => event_loop.set_control_flow(ControlFlow::WaitUntil(t)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

/// Open the main window for `args` and run the event loop until it is closed.
///
/// Returns the process exit code: success on a normal close, failure if the event loop or
/// window could not be created. A warning for a bad path is written to stderr first.
///
/// Test hook: when the environment variable `NUCE_TEST_REPORT=1` is set, a line
/// `redraw size=WxH scale=S` is printed per redraw and `shown title=... inner_size=WxH scale=S`
/// once the window becomes visible (sizes are physical pixels). It is read once at startup.
pub fn run<A: App>(args: &Args, app: A) -> ExitCode {
    let (title, warning) = title_for(args.path.as_deref());
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("nuce: failed to create event loop: {e}");
            return ExitCode::FAILURE;
        }
    };
    event_loop.set_control_flow(ControlFlow::Wait);
    let waker = Waker(event_loop.create_proxy());
    let mut handler = Handler {
        app,
        title,
        window: None,
        shown: false,
        backoff: SkipBackoff::default(),
        report: std::env::var_os("NUCE_TEST_REPORT").is_some_and(|v| v == "1"),
        exit_code: ExitCode::SUCCESS,
        modifiers: ModifiersState::empty(),
        icons: IconCache::default(),
    };
    handler.app.on_waker(waker);
    if let Err(e) = event_loop.run_app(&mut handler) {
        eprintln!("nuce: event loop error: {e}");
        return ExitCode::FAILURE;
    }
    // Release the window (and anything the app attached to it) before exiting.
    drop(handler.window.take());
    handler.exit_code
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // spec: platform/window-title-reflects-opened-folder
    #[test]
    fn existing_dir_sets_title() {
        let base = std::env::temp_dir().join(format!("nuce-title-{}", std::process::id()));
        let dir = base.join("demo");
        std::fs::create_dir_all(&dir).unwrap();
        let (t, w) = title_for(Some(&dir));
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(t, "demo - Nuce");
        assert!(w.is_none());
    }

    // spec: platform/window-title-reflects-opened-folder
    #[test]
    fn nonexistent_path_warns_and_keeps_default_title() {
        let p = PathBuf::from("/does/not/exist");
        let (t, w) = title_for(Some(&p));
        assert_eq!(t, "Nuce");
        assert!(w.unwrap().contains("/does/not/exist"));
    }

    // spec: platform/window-title-reflects-opened-folder
    #[test]
    fn existing_file_sets_title_without_warning() {
        let f = std::env::temp_dir().join(format!("nuce-todo-{}.txt", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        let r = title_for(Some(&f));
        std::fs::remove_file(&f).unwrap();
        assert_eq!(
            r,
            (format!("nuce-todo-{}.txt - Nuce", std::process::id()), None)
        );
    }

    // spec: platform/mouse-cursor-icon
    #[test]
    fn repeated_text_icon_is_forwarded_once() {
        let mut c = IconCache::default();
        assert_eq!(c.update(CursorIcon::Text), Some(CursorIcon::Text));
        assert_eq!(c.update(CursorIcon::Text), None);
        assert_eq!(c.update(CursorIcon::Default), Some(CursorIcon::Default));
    }

    // spec: platform/native-main-window
    #[test]
    fn no_path_gives_default_title() {
        assert_eq!(title_for(None), ("Nuce".to_owned(), None));
    }

    // spec: platform/native-main-window
    #[test]
    fn skip_backoff_stops_retrying_after_the_cap_and_resets() {
        let mut b = SkipBackoff::default();
        for _ in 0..MAX_CONSECUTIVE_SKIPS {
            assert!(b.skipped());
        }
        assert!(
            !b.skipped(),
            "must stop re-requesting redraws after the cap"
        );
        b.reset();
        assert!(b.skipped(), "an event resets the count");
    }

    #[test]
    fn geometry_constants_match_spec() {
        assert_eq!(DEFAULT_SIZE, (1200, 800));
        assert_eq!(MIN_SIZE, (400, 270));
    }
}
