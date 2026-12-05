//! [`Editor`]: owns the document, cursors, view model, scroll state, options and blink state,
//! and paints them into a [`nuce_render::Scene`]. Input handling and commands are driven from
//! outside (added by later tasks); this module has the state and the painting entry point.

use crate::blink::Blink;
use crate::colors::EditorColors;
use crate::cursor::Cursors;
use crate::goto_line::GotoState;
use crate::layout::LayoutInfo;
use crate::metrics::FontMetrics;
use crate::options::EditorOptions;
use crate::paint::{self, PaintCache, PaintParams, PointerUi, SliderState};
use crate::scroll::{ScrollParams, ScrollState};
use crate::view_model::ViewModel;
use crate::wrap::{WrapConfig, WrapTuning, WrappedViewModel};
use nuce_render::{Fonts, Scene};
use nuce_syntax::{ColorTheme, LanguageId, Registry, RegistryHandle, TokenizedDocument};
use nuce_text::{Document, Selection};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// The result of painting a frame.
pub struct PaintResult {
    pub scene: Scene,
    /// Another frame is needed soon (word-wrap results are still being applied).
    pub needs_redraw: bool,
}

/// The editor view.
pub struct Editor {
    pub(crate) doc: Document,
    pub(crate) cursors: Cursors,
    pub(crate) view: WrappedViewModel,
    pub(crate) scroll: ScrollState,
    pub(crate) options: EditorOptions,
    pub(crate) metrics: FontMetrics,
    /// The scale factor `metrics` were measured at (`None`: provisional metrics).
    pub(crate) measured_scale: Option<f64>,
    pub(crate) baseline_offset: f64,
    pub(crate) layout: LayoutInfo,
    pub(crate) colors: EditorColors,
    pub(crate) size: (f64, f64),
    pub(crate) scale: f64,
    pub(crate) focused: bool,
    pub(crate) blink: Blink,
    /// Version and selections seen at the last blink check.
    pub(crate) seen: (u64, Vec<Selection>),
    pub(crate) pointer: PointerUi,
    pub(crate) goto: GotoState,
    pub(crate) cache: PaintCache,
    pub(crate) input: crate::input::InputState,
    pub(crate) goto_saved: Option<crate::commands::GotoSaved>,
    /// What the editor last wrote to the clipboard, with its copy metadata.
    pub(crate) clipboard_meta: Option<nuce_text::ClipboardData>,
    /// The color theme: the source of `colors` and of token colors and font styles.
    pub(crate) theme: ColorTheme,
    /// The document's tokens, when its language has a grammar (see [`Self::set_language`]).
    pub(crate) tokens: Option<TokenizedDocument>,
    /// The waker handed to word wrap and the tokenizer: wakes the host at most once per frame.
    pub(crate) waker: crate::wrap::Waker,
    /// A wake was sent and no frame has been painted since.
    pub(crate) wake_pending: Arc<AtomicBool>,
}

/// Wraps `inner` so that it fires once and then stays quiet until `pending` is cleared (by the
/// next paint). Workers can post about 500 batches a second; the host needs one wake per frame.
fn coalescing(inner: crate::wrap::Waker, pending: Arc<AtomicBool>) -> crate::wrap::Waker {
    Arc::new(move || {
        if !pending.swap(true, Ordering::AcqRel) {
            inner();
        }
    })
}

fn provisional_metrics(options: &EditorOptions) -> FontMetrics {
    let w = options.font_size * 0.6;
    FontMetrics::from_advances(options.effective_line_height(), w, &[w], w)
}

impl Editor {
    /// An editor over `doc` with no size yet (call [`Self::set_size`]).
    #[must_use]
    pub fn new(doc: Document, options: EditorOptions) -> Self {
        Self::with_waker(doc, options, Arc::new(|| {}))
    }

    /// Like [`Self::new`] with an explicit color theme (the default is `Dark 2026`).
    #[must_use]
    pub fn with_theme(doc: Document, options: EditorOptions, theme: ColorTheme) -> Self {
        Self::with_parts(doc, options, Arc::new(|| {}), WrapTuning::default(), theme)
    }

    /// Like [`Self::with_waker`] with an explicit (shared, already loaded) color theme, so an
    /// application loads its theme once instead of once per editor.
    #[must_use]
    pub fn with_theme_and_waker(
        doc: Document,
        options: EditorOptions,
        waker: crate::wrap::Waker,
        theme: ColorTheme,
    ) -> Self {
        Self::with_parts(doc, options, waker, WrapTuning::default(), theme)
    }

    /// Like [`Self::new`], with a callback that wakes the UI loop when background word wrap
    /// has results.
    #[must_use]
    pub fn with_waker(doc: Document, options: EditorOptions, waker: crate::wrap::Waker) -> Self {
        Self::with_tuning(doc, options, waker, WrapTuning::default())
    }

    /// Like [`Self::with_waker`] with explicit word-wrap tunables (for deterministic tests, for
    /// example `WorkerMode::Manual`).
    #[doc(hidden)]
    #[must_use]
    pub fn with_tuning(
        doc: Document,
        options: EditorOptions,
        waker: crate::wrap::Waker,
        tuning: WrapTuning,
    ) -> Self {
        Self::with_parts(doc, options, waker, tuning, ColorTheme::default())
    }

    /// Everything the other constructors take.
    #[doc(hidden)]
    #[must_use]
    pub fn with_parts(
        doc: Document,
        options: EditorOptions,
        waker: crate::wrap::Waker,
        tuning: WrapTuning,
        theme: ColorTheme,
    ) -> Self {
        let wake_pending = Arc::new(AtomicBool::new(false));
        let waker = coalescing(waker, wake_pending.clone());
        let metrics = provisional_metrics(&options);
        let layout = LayoutInfo::compute(&options, &metrics, 0.0, 0.0, doc.buffer().line_count());
        let cfg = wrap_config(&options, &layout);
        let view = WrappedViewModel::new(doc.buffer(), cfg, tuning, waker.clone());
        let scroll = ScrollState::new(
            ScrollParams::from_options(&options),
            metrics.line_height,
            metrics.typical_halfwidth,
        );
        let mut editor = Self {
            doc,
            cursors: Cursors::new(),
            view,
            scroll,
            options,
            metrics,
            measured_scale: None,
            baseline_offset: 0.0,
            layout,
            colors: EditorColors::from_theme(&theme),
            size: (0.0, 0.0),
            scale: 1.0,
            focused: false,
            blink: Blink::new(),
            seen: (0, Vec::new()),
            pointer: PointerUi::default(),
            goto: GotoState::default(),
            cache: PaintCache::default(),
            input: crate::input::InputState::default(),
            goto_saved: None,
            clipboard_meta: None,
            theme,
            tokens: None,
            waker,
            wake_pending,
        };
        editor.relayout();
        editor
    }

    // --- accessors ---

    #[must_use]
    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.doc
    }

    #[must_use]
    pub fn cursors(&self) -> &Cursors {
        &self.cursors
    }

    pub fn cursors_mut(&mut self) -> &mut Cursors {
        &mut self.cursors
    }

    #[must_use]
    pub fn options(&self) -> &EditorOptions {
        &self.options
    }

    #[must_use]
    pub fn metrics(&self) -> &FontMetrics {
        &self.metrics
    }

    #[must_use]
    pub fn layout(&self) -> &LayoutInfo {
        &self.layout
    }

    #[must_use]
    pub fn colors(&self) -> &EditorColors {
        &self.colors
    }

    #[must_use]
    pub fn scroll(&self) -> &ScrollState {
        &self.scroll
    }

    pub fn scroll_mut(&mut self) -> &mut ScrollState {
        &mut self.scroll
    }

    #[must_use]
    pub fn view(&self) -> &WrappedViewModel {
        &self.view
    }

    pub fn view_mut(&mut self) -> &mut WrappedViewModel {
        &mut self.view
    }

    #[must_use]
    pub fn goto(&self) -> &GotoState {
        &self.goto
    }

    pub fn goto_mut(&mut self) -> &mut GotoState {
        &mut self.goto
    }

    #[must_use]
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// The model lines that have a shaped line in the cache (for tests and diagnostics).
    #[must_use]
    pub fn shaped_model_lines(&self) -> Vec<u32> {
        self.cache.model_lines()
    }

    #[must_use]
    pub fn theme(&self) -> &ColorTheme {
        &self.theme
    }

    // --- syntax highlighting ---

    /// Starts tokenizing the document as `language` with the process-wide grammar registry and
    /// a worker thread. Returns whether tokens will be produced: a language without a grammar
    /// (`plaintext`) or a document over the size limits stays unhighlighted for good.
    ///
    /// The registry's theme is set to this editor's, so token colors match it. In M1 every
    /// editor that shares a registry must use the same theme (the registry holds one).
    pub fn set_language(&mut self, language: &LanguageId) -> bool {
        self.set_language_with(
            Registry::builtin(),
            language,
            nuce_syntax::WorkerMode::Thread,
        )
    }

    /// Like [`Self::set_language`] over `registry`, with the tokenizer running as `mode`
    /// (`WorkerMode::Manual` for deterministic tests: step it through
    /// [`Self::tokenizer_mut`]).
    pub fn set_language_with(
        &mut self,
        registry: impl Into<RegistryHandle>,
        language: &LanguageId,
        mode: nuce_syntax::WorkerMode,
    ) -> bool {
        let registry = registry.into();
        // A no-op when the registry already has this theme.
        registry
            .get()
            .set_theme_named(self.theme.id(), self.theme.provider());
        self.tokens = TokenizedDocument::open(
            registry,
            language,
            self.doc.buffer(),
            self.waker.clone(),
            mode,
        );
        // Record edits only when someone replays them (a plaintext or too large document would
        // otherwise queue rope snapshots forever).
        if self.tokens.is_some() {
            self.doc.enable_content_changes();
            let _ = self.doc.take_content_changes();
        } else {
            self.doc.disable_content_changes();
        }
        self.cache.clear();
        self.tokens.is_some()
    }

    /// The tokenizer, when the document has one.
    #[must_use]
    pub fn tokenizer(&self) -> Option<&TokenizedDocument> {
        self.tokens.as_ref()
    }

    pub fn tokenizer_mut(&mut self) -> Option<&mut TokenizedDocument> {
        self.tokens.as_mut()
    }

    /// Hands the tokenizer the content changes made since the last call, one batch at a time.
    pub(crate) fn forward_content_changes(&mut self) {
        let Some(tokens) = self.tokens.as_mut() else {
            // Nobody replays them: never let a queue build up.
            let _ = self.doc.take_content_changes();
            return;
        };
        for batch in self.doc.take_content_changes() {
            tokens.accept_edit(&batch.buffer_after, &batch.edits);
        }
    }

    /// How many lines have been shaped since the editor was created (a color-only change never
    /// adds to it).
    #[doc(hidden)]
    #[must_use]
    pub fn shape_count(&self) -> u64 {
        self.cache.shape_count()
    }

    // --- state the painter reads ---

    /// Sets the size in logical pixels and the scale factor. A new scale re-measures the font
    /// at the next paint.
    pub fn set_size(&mut self, width: f64, height: f64, scale: f64) {
        self.size = (width, height);
        self.scale = scale;
        self.relayout();
    }

    /// Focus gained or lost. Gaining focus restarts the blink; an unfocused editor draws no
    /// cursor and wants no blink frames.
    pub fn set_focus(&mut self, focused: bool) {
        if focused && !self.focused {
            self.blink.restart();
        }
        self.focused = focused;
    }

    /// Makes the cursors visible and restarts the 500 ms phase at the next tick or paint.
    pub fn restart_blink(&mut self) {
        self.blink.restart();
    }

    /// The mouse pointer is over the editor (the scrollbar sliders are drawn while it is).
    pub fn set_pointer_over(&mut self, over: bool) {
        self.pointer.over_editor = over;
    }

    pub fn set_vertical_slider_state(&mut self, state: SliderState) {
        self.pointer.vertical_slider = state;
    }

    pub fn set_horizontal_slider_state(&mut self, state: SliderState) {
        self.pointer.horizontal_slider = state;
    }

    #[must_use]
    pub fn pointer_ui(&self) -> PointerUi {
        self.pointer
    }

    // --- blink ---

    fn sync_blink(&mut self, now: Instant) {
        let current = self.doc.selections().as_slice();
        let version = self.doc.version_id();
        if self.seen.0 != version || self.seen.1 != current {
            self.seen = (version, current.to_vec());
            self.blink.restart();
        }
        self.blink.observe(now);
    }

    /// Advances the blink clock to `now`. Any selection or text change since the last call
    /// restarts the blink.
    pub fn tick(&mut self, now: Instant) {
        self.sync_blink(now);
    }

    /// The next time the cursor toggles, for scheduling a redraw; `None` when unfocused.
    #[must_use]
    pub fn next_wakeup(&self) -> Option<Instant> {
        self.blink.next_toggle(self.focused)
    }

    /// Whether cursors are drawn at `now` (focused and in the visible blink phase).
    #[must_use]
    pub fn cursor_visible(&self, now: Instant) -> bool {
        self.blink.visible(now, self.focused)
    }

    // --- layout ---

    /// Measures the font the first time and whenever the scale factor changes.
    pub fn ensure_metrics(&mut self, fonts: &mut Fonts) {
        if self.measured_scale == Some(self.scale) {
            return;
        }
        #[allow(clippy::cast_possible_truncation)] // scale factors are small
        let scale_f32 = self.scale as f32;
        self.metrics = FontMetrics::measure(fonts, &self.options, scale_f32);
        let family = paint::font_family(&self.options).to_owned();
        let px = paint::shaping_px(&self.options, self.scale);
        self.baseline_offset = f64::from(fonts.baseline_below_center(&family, px)) / self.scale;
        self.measured_scale = Some(self.scale);
        self.cache.clear();
        self.scroll.reset_max_line_width();
        self.relayout();
    }

    pub(crate) fn relayout(&mut self) {
        let buf = self.doc.buffer();
        self.layout = LayoutInfo::compute(
            &self.options,
            &self.metrics,
            self.size.0,
            self.size.1,
            buf.line_count(),
        );
        self.scroll.line_height = self.metrics.line_height;
        self.scroll.typical_halfwidth = self.metrics.typical_halfwidth;
        let cfg = wrap_config(&self.options, &self.layout);
        let top = self
            .view
            .set_config(buf, cfg, self.scroll.top(), self.metrics.line_height);
        self.scroll
            .set_view_line_count(self.view.view_line_count(buf));
        self.scroll
            .set_viewport(self.layout.content_width, self.layout.height);
        self.scroll.set_top(top);
    }

    // --- painting ---

    /// Builds the scene for the viewport. Call [`Self::set_size`] first.
    pub fn paint(&mut self, fonts: &mut Fonts, now: Instant) -> PaintResult {
        self.ensure_metrics(fonts);
        self.sync_blink(now);
        // Clear before polling: a worker that posts after this point wakes the host again.
        self.wake_pending.store(false, Ordering::Release);
        self.forward_content_changes();
        if let Some(tokens) = self.tokens.as_mut() {
            tokens.poll();
        }
        self.relayout();
        let buf = self.doc.buffer();
        let update = self.view.prepare_frame(
            buf,
            self.scroll.top(),
            self.layout.height,
            self.metrics.line_height,
        );
        self.scroll
            .set_view_line_count(self.view.view_line_count(buf));
        self.scroll.set_top(update.scroll_top);
        if let Some(tokens) = self.tokens.as_mut() {
            let count = self.view.view_line_count(buf);
            let visible = crate::view_model::visible_view_lines(
                self.scroll.top(),
                self.layout.height,
                self.metrics.line_height,
                count,
            );
            if !visible.is_empty() {
                let first = self.view.view_line_span(buf, visible.start).0;
                let last = self.view.view_line_span(buf, visible.end - 1).0;
                tokens.set_viewport(first..last + 1);
            }
        }
        let scene = paint::build_scene(PaintParams {
            fonts,
            doc: &self.doc,
            cursors: &self.cursors,
            view: &self.view as &dyn ViewModel,
            options: &self.options,
            metrics: &self.metrics,
            layout: &self.layout,
            colors: &self.colors,
            scroll: &mut self.scroll,
            scale: self.scale,
            focused: self.focused,
            cursor_visible: self.blink.visible(now, self.focused),
            pointer: self.pointer,
            goto: &self.goto,
            cache: &mut self.cache,
            baseline_offset: self.baseline_offset,
            tokens: self.tokens.as_ref(),
            theme: &self.theme,
        });
        PaintResult {
            scene,
            needs_redraw: update.more_pending,
        }
    }
}

fn wrap_config(options: &EditorOptions, layout: &LayoutInfo) -> WrapConfig {
    WrapConfig {
        mode: options.word_wrap,
        word_wrap_column: options.word_wrap_column,
        viewport_column: layout.viewport_column,
        tab_size: options.tab_size,
        indent: options.wrapping_indent,
    }
}
