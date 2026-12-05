//! The application: owns the renderer and draws the placeholder scene.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use crate::keys::Platform;
use crate::measure::{ProcessStart, Report};
use crate::route::route;
use nuce_editor::{ClipboardRequest, Editor, EditorOptions, Response, colors::render_color};
use nuce_platform::{
    App, CursorIcon, FramePresented, InputEvent, PhysicalSize, Waker, Window, clipboard,
};
use nuce_render::{
    Color, FontConfig, FontLoader, FrameStatus, Item, Rect, RenderError, Renderer, RendererOptions,
    Scene, TextStyle, codicon,
};
use nuce_syntax::ColorTheme;
use nuce_text::io::{LoadError, LoadedDocument};
use nuce_text::{Document, Eol};

/// Fallback placeholder background, used only if the theme has no `editor.background`.
const BACKGROUND: Color = Color::hex(0x001F_1F1F);

/// Results handed from worker threads to the UI thread; each producer wakes the event loop.
#[derive(Default)]
struct Shared {
    loaded: Mutex<Option<Result<LoadedDocument, LoadError>>>,
    pastes: Mutex<Vec<Option<String>>>,
    waker: Mutex<Option<Waker>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Shared {
    fn wake(&self) {
        if let Some(w) = lock(&self.waker).as_ref() {
            w.wake();
        }
    }
}

#[allow(clippy::struct_excessive_bools)] // independent test hooks and state flags
pub struct NuceApp {
    /// Font worker, started before the event loop so it overlaps window and GPU setup.
    fonts: Option<FontLoader>,
    renderer: Option<Renderer>,
    report: bool,
    /// Wakes the event loop from the font-discovery worker.
    waker: Option<Waker>,
    /// `--measure-startup`: the process start; `None` in normal runs.
    measure: Option<ProcessStart>,
    /// Set once the measurement was printed; ends the event loop.
    done: bool,
    shared: Arc<Shared>,
    /// The default color theme (`Dark 2026`), loaded once at startup and shared by every editor.
    theme: ColorTheme,
    /// The file argument, for language identification when its content arrives.
    path: Option<PathBuf>,
    /// The editor filling the window: present for a file argument (empty until loaded; dropped
    /// again, so the placeholder scene shows, when loading fails).
    editor: Option<Editor>,
    /// Last size given to the editor: (logical width, logical height, scale).
    editor_size: Option<(f64, f64, f64)>,
    /// A file load is pending: the placeholder editor is replaced when it finishes, so input
    /// other than focus changes is ignored until then.
    loading: bool,
    icon: CursorIcon,
    /// `NUCE_TEST_ASSUME_FOCUS=1`: the editor behaves as focused even if the WM never says so.
    assume_focus: bool,
    /// `NUCE_TEST_ASSUME_FOCUS=0`: the editor stays unfocused and ignores focus events.
    force_unfocused: bool,
}

impl NuceApp {
    /// `path` is the command-line path argument; an existing file starts loading right away on
    /// a worker thread (the first frame does not wait for it).
    pub fn new(measure: Option<ProcessStart>, path: Option<&Path>) -> Self {
        let shared = Arc::new(Shared::default());
        // The only syntax-related work at startup: the theme's include chain (no grammar, no
        // language registry, no tokenizer thread).
        let theme = ColorTheme::default();
        let assume_focus = std::env::var_os("NUCE_TEST_ASSUME_FOCUS").is_some_and(|v| v == "1");
        let force_unfocused = std::env::var_os("NUCE_TEST_ASSUME_FOCUS").is_some_and(|v| v == "0");
        let mut editor = None;
        let mut loading = false;
        if let Some(path) = path.filter(|p| p.is_file()) {
            let s = Arc::clone(&shared);
            let started = nuce_text::io::load(path, default_eol(), move |result| {
                if let Err(e) = &result {
                    eprintln!("nuce: error: {e}");
                }
                *lock(&s.loaded) = Some(result);
                s.wake();
            });
            match started {
                Ok(_) => {
                    editor = Some(Self::new_editor(
                        Document::from_text("", Eol::Lf),
                        &shared,
                        &theme,
                    ));
                    loading = true;
                }
                Err(e) => eprintln!("nuce: error: {e}"),
            }
        }
        if let Some(e) = editor.as_mut() {
            e.set_focus(assume_focus);
        }
        Self {
            shared,
            theme,
            path: path.filter(|_| loading).map(Path::to_path_buf),
            editor,
            editor_size: None,
            loading,
            icon: CursorIcon::Default,
            assume_focus,
            force_unfocused,
            fonts: Some(FontLoader::spawn(FontConfig::default())),
            renderer: None,
            report: std::env::var_os("NUCE_TEST_REPORT").is_some_and(|v| v == "1"),
            waker: None,
            measure,
            done: false,
        }
    }

    fn new_editor(doc: Document, shared: &Arc<Shared>, theme: &ColorTheme) -> Editor {
        let s = Arc::clone(shared);
        Editor::with_theme_and_waker(
            doc,
            EditorOptions::default(),
            Arc::new(move || s.wake()),
            theme.clone(),
        )
    }

    /// The editor for a loaded file: its language is identified from the path (reading the
    /// first line from the loaded text only when the path decides nothing) and handed to the
    /// editor, which tokenizes on a worker thread.
    fn open_editor(
        doc: Document,
        path: Option<&Path>,
        shared: &Arc<Shared>,
        theme: &ColorTheme,
    ) -> Editor {
        let language = path.map(|p| {
            nuce_syntax::languages::identify(p, || {
                Some(
                    doc.buffer()
                        .line_head(0, nuce_syntax::languages::FIRST_LINE_CHARS),
                )
            })
        });
        let mut editor = Self::new_editor(doc, shared, theme);
        if let Some(language) = language {
            editor.set_language(&language);
        }
        editor
    }

    /// Placeholder scene until the workbench exists: a bordered panel, a label and an icon.
    fn scene(theme: &ColorTheme) -> Scene {
        let background = theme
            .color("editor.background")
            .map_or(BACKGROUND, render_color);
        let mut scene = Scene::new(background);
        let panel = Rect::new(24.0, 24.0, 220.0, 72.0);
        scene.rect_with_border(panel, Color::hex(0x0025_2526), 1.0, Color::hex(0x002B_2B2B));
        scene.icon(
            codicon::code_point("files").unwrap_or('\u{eaf0}'),
            Rect::new(32.0, 32.0, 56.0, 56.0),
            24.0,
            Color::hex(0x00CC_CCCC),
        );
        scene.text(
            100.0,
            64.0,
            "Nuce",
            &TextStyle::new("monospace", 14.0, Color::hex(0x00CC_CCCC)),
        );
        scene
    }
}

fn default_eol() -> Eol {
    if cfg!(windows) { Eol::CrLf } else { Eol::Lf }
}

/// Perform the clipboard request of a response (never on the UI thread: the clipboard has its
/// own thread; a read delivers through the shared slot and the waker).
fn perform(resp: &Response, shared: &Arc<Shared>) {
    match &resp.clipboard {
        Some(ClipboardRequest::Write { text }) => clipboard::write(text.clone()),
        Some(ClipboardRequest::Read) => {
            let s = Arc::clone(shared);
            clipboard::read(move |text| {
                lock(&s.pastes).push(text);
                s.wake();
            });
        }
        None => {}
    }
}

/// `NUCE_TEST_REPORT` line describing what the editor shows: the text drawn (numbers and
/// lines, `|`-separated) and the primary cursor (1-based line and column in characters).
fn editor_report(editor: &Editor, scene: &Scene) -> String {
    let texts: Vec<&str> = scene
        .commands()
        .iter()
        .filter_map(|i| match i {
            Item::Text { text, .. } | Item::StyledText { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let doc = editor.document();
    let at = doc.selections().primary().active;
    format!(
        "editor lines={} cursor={}:{} texts={}",
        doc.buffer().line_count(),
        at.line + 1,
        at.column + 1,
        texts.join("|")
    )
}

fn fail(e: &RenderError) -> ! {
    eprintln!("nuce: {e}");
    std::process::exit(1);
}

impl NuceApp {
    /// Apply what worker threads delivered, and keep the editor sized to the window.
    #[allow(clippy::too_many_arguments)] // the window state of one frame
    fn sync_editor(
        editor: &mut Editor,
        shared: &Arc<Shared>,
        theme: &ColorTheme,
        path: Option<&Path>,
        last_size: &mut Option<(f64, f64, f64)>,
        assume_focus: bool,
        r: &mut Renderer,
        size: PhysicalSize<u32>,
        scale: f64,
    ) -> bool {
        let logical = (
            f64::from(size.width) / scale,
            f64::from(size.height) / scale,
            scale,
        );
        let loaded = lock(&shared.loaded).take();
        let finished = matches!(loaded, Some(Ok(_)));
        if let Some(Ok(doc)) = loaded {
            let focused = editor.is_focused();
            *editor = Self::open_editor(Document::from_loaded(doc), path, shared, theme);
            editor.set_focus(focused || assume_focus);
            *last_size = None;
        }
        if *last_size != Some(logical) {
            editor.set_size(logical.0, logical.1, logical.2);
            *last_size = Some(logical);
        }
        let pastes = std::mem::take(&mut *lock(&shared.pastes));
        for text in pastes {
            let _ = editor.paste_text(text, r.fonts(), Instant::now());
        }
        finished
    }
}

impl App for NuceApp {
    fn on_window_created(&mut self, window: &Arc<Window>) {
        let Some(fonts) = self.fonts.take() else {
            return;
        };
        let size = window.inner_size();
        let waker = self.waker.clone();
        let options = RendererOptions {
            waker: waker.map(|w| -> nuce_render::Waker { Arc::new(move || w.wake()) }),
            ..RendererOptions::default()
        };
        match Renderer::new_for_window(window, (size.width, size.height), fonts, options) {
            Ok(r) => {
                if self.report {
                    let info = r.adapter_info();
                    println!("adapter kind={:?} name={}", r.adapter_kind(), info.name);
                }
                self.renderer = Some(r);
            }
            // No adapter at all (or no usable device): report and exit 1 instead of panicking.
            Err(e) => fail(&e),
        }
    }

    fn exit_requested(&self) -> bool {
        self.done
    }

    fn on_waker(&mut self, waker: Waker) {
        *lock(&self.shared.waker) = Some(waker.clone());
        self.waker = Some(waker);
        // A fast load can finish before the loop exists.
        if lock(&self.shared.loaded).is_some() {
            self.shared.wake();
        }
    }

    fn on_input(&mut self, event: &InputEvent) -> bool {
        let (Some(editor), Some(r)) = (self.editor.as_mut(), self.renderer.as_mut()) else {
            return false;
        };
        if self.loading && !matches!(event, InputEvent::Focus(_)) {
            return false;
        }
        let now = Instant::now();
        if self.force_unfocused && matches!(event, InputEvent::Focus(_)) {
            editor.set_focus(false);
            return false;
        }
        let resp = route(editor, r.fonts(), event, Platform::CURRENT, now);
        if self.assume_focus && matches!(event, InputEvent::Focus(_)) {
            editor.set_focus(true);
        }
        let Some(resp) = resp else {
            return false;
        };
        self.icon = resp.cursor_icon;
        perform(&resp, &self.shared);
        resp.redraw
    }

    fn cursor_icon(&self) -> CursorIcon {
        self.icon
    }

    fn next_wakeup(&self) -> Option<Instant> {
        self.editor.as_ref().and_then(Editor::next_wakeup)
    }

    fn on_resized(&mut self, size: PhysicalSize<u32>, _scale_factor: f64) {
        if let Some(r) = &mut self.renderer {
            r.resize((size.width, size.height));
        }
    }

    fn on_redraw(&mut self, size: PhysicalSize<u32>, scale_factor: f64) -> FramePresented {
        let Some(r) = &mut self.renderer else {
            return FramePresented::Presented;
        };
        // A failed load (already reported on stderr) keeps the placeholder scene.
        if matches!(lock(&self.shared.loaded).as_ref(), Some(Err(_))) {
            lock(&self.shared.loaded).take();
            self.editor = None;
        }
        let scene = match self.editor.as_mut() {
            Some(editor) => {
                if Self::sync_editor(
                    editor,
                    &self.shared,
                    &self.theme,
                    self.path.as_deref(),
                    &mut self.editor_size,
                    self.assume_focus,
                    r,
                    size,
                    scale_factor,
                ) {
                    self.loading = false;
                }
                let painted = editor.paint(r.fonts(), Instant::now());
                if painted.needs_redraw {
                    self.shared.wake();
                }
                if self.report {
                    println!("{}", editor_report(editor, &painted.scene));
                }
                painted.scene
            }
            None => Self::scene(&self.theme),
        };
        match r.render_window(&scene, (size.width, size.height), scale_factor) {
            Ok(FrameStatus::Presented { width, height }) => {
                // Right after present returned: the first_frame_ms timestamp.
                let presented_at = std::time::Instant::now();
                if let Some(start) = self.measure.filter(|_| !self.done) {
                    let report = Report::new(
                        start.elapsed_at(presented_at),
                        r.timings().gpu.gpu_init,
                        r.adapter_kind(),
                    );
                    let mut out = std::io::stdout().lock();
                    let _ = out.write_all(report.render().as_bytes());
                    #[cfg(feature = "counters")]
                    let _ = out.write_all(crate::measure::counters_report().as_bytes());
                    let _ = out.flush();
                    self.done = true;
                }
                if self.report {
                    println!("frame n={} size={width}x{height}", r.frames_presented());
                    if r.frames_presented() == 1 {
                        let t = r.timings();
                        let (defaults, enumerated) = {
                            let f = r.fonts();
                            (f.defaults().clone(), f.full_enumeration_happened())
                        };
                        println!(
                            "fonts monospace={:?} ui={:?} full_enumeration={enumerated}",
                            defaults.monospace, defaults.ui
                        );
                        println!(
                            "startup gpu_init_ms={:.1} font_init_ms={:.1}",
                            t.gpu.gpu_init.as_secs_f64() * 1000.0,
                            t.font_init.map_or(-1.0, |d| d.as_secs_f64() * 1000.0),
                        );
                    }
                }
                FramePresented::Presented
            }
            // Nothing to draw (minimized): do not make the platform spin on redraws.
            // Not visible (minimized/hidden/covered): report Presented so the window gets shown
            // instead of being retried forever. Trade-off (macOS Metal reports Occluded for a
            // still-hidden window): it may appear briefly unpainted and is painted when the
            // platform redraws on Occluded(false).
            Ok(FrameStatus::ZeroSized | FrameStatus::Occluded) => FramePresented::Presented,
            Ok(FrameStatus::Skipped) => FramePresented::Skipped,
            Err(e) => fail(&e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nuce_assets::counters::{Category, count};

    // spec: performance/lazy-syntax-loading-at-startup
    // spec: assets/embedded-assets-with-lazy-access
    #[test]
    fn empty_workspace_startup_touches_no_syntax_code_beyond_the_theme() {
        // The counters are process-wide and other tests build editors (which load the theme) in
        // parallel threads, so the real check runs alone in a child process.
        const CHILD: &str = "NUCE_COUNTERS_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "app::tests::empty_workspace_startup_touches_no_syntax_code_beyond_the_theme",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("1 passed"),
                "the child ran no test (renamed?): {stdout}"
            );
            return;
        }
        // What loading the default theme costs on its own.
        nuce_assets::counters::reset();
        let _ = ColorTheme::default();
        let theme_lookups = count(Category::Theme);
        let index_lookups = count(Category::Index);
        assert!(
            (1..=8).contains(&theme_lookups),
            "the include chain is a few files: {theme_lookups}"
        );

        nuce_assets::counters::reset();
        nuce_syntax::counters::reset();
        let app = NuceApp::new(None, None);
        assert!(app.editor.is_none() && app.path.is_none());

        assert_eq!(nuce_syntax::counters::grammar_parses(), 0);
        assert_eq!(nuce_syntax::counters::regex_compiles(), 0);
        assert_eq!(nuce_syntax::counters::worker_threads(), 0);
        assert_eq!(nuce_syntax::counters::tokenize_calls(), 0);
        assert_eq!(nuce_syntax::counters::language_registries(), 0);
        assert_eq!(count(Category::Grammar), 0);
        assert_eq!(count(Category::LanguageConfiguration), 0);
        // Only Dark 2026's include chain: the same lookups as loading it by itself.
        assert_eq!(count(Category::Theme), theme_lookups);
        assert_eq!(count(Category::Index), index_lookups);
    }
}
