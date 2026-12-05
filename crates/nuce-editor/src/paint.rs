//! Painting: builds a [`nuce_render::Scene`] for the viewport only.
//!
//! Draw order: background, current-line border, Go to Line range highlight, selections, indent
//! guides, text, (a cover over the gutter when scrolled sideways), line numbers, cursors,
//! scrollbar sliders, the Go to Line box.
//!
//! x positions come from shaping each visible line (see [`ShapedLine`]): tabs are expanded to
//! spaces first and a byte map leads back to the original columns, so proportional fallback
//! glyphs work. Shaped lines are cached by (model line, text and font-style-run hash, segment)
//! and the cache is cleared above [`CACHE_LIMIT`] entries; off-screen lines are never shaped.
//!
//! Each line is drawn as one styled run. Its spans come from the line's tokens (byte offsets on
//! the model line) mapped through the segment and the tab expansion, colored by the theme.
//! Colors are not part of the cache key (a color change never reshapes); the bold and italic
//! runs are, because a bold or italic face can have other advances.

use crate::colors::{EditorColors, GotoBoxColors, render_color};
use crate::columns;
use crate::cursor::Cursors;
use crate::goto_line::GotoState;
use crate::guides::Guides;
use crate::layout::{HORIZONTAL_SCROLLBAR_HEIGHT, LayoutInfo, VERTICAL_SCROLLBAR_WIDTH};
use crate::metrics::FontMetrics;
use crate::options::{EditorOptions, LineNumbers, RenderLineHighlight};
use crate::scroll::ScrollState;
use crate::view_model::{ViewModel, visible_view_lines};
use nuce_render::{Color, Fonts, Rect, Scene, SpanStyle, TextStyle};
use nuce_syntax::{ColorTheme, TokenizedDocument};
use nuce_text::{Document, Position, Range as TextRange};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

/// The shaped-line cache is cleared when it holds this many entries.
pub const CACHE_LIMIT: usize = 512;

/// Width of the cursor bar when `editor.cursorWidth` is 0.
pub const DEFAULT_CURSOR_WIDTH: f64 = 2.0;

/// The tokens and the theme that color them.
#[derive(Clone, Copy)]
pub struct Syntax<'a> {
    pub tokens: &'a TokenizedDocument,
    pub theme: &'a ColorTheme,
}

/// The look of a slider (`scrollbarSlider.*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliderState {
    #[default]
    Normal,
    /// The pointer is over the slider.
    Hover,
    /// The slider is being dragged.
    Active,
}

/// Pointer-dependent state the painter reads. Input handling drives it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerUi {
    /// The mouse pointer is over the editor.
    pub over_editor: bool,
    pub vertical_slider: SliderState,
    pub horizontal_slider: SliderState,
}

/// One shaped view-line segment: the text as drawn and where each original column sits.
#[derive(Debug)]
pub struct ShapedLine {
    /// The text as drawn: tabs expanded to spaces, cut at `stopRenderingLineAfter`.
    pub text: String,
    /// Width in logical pixels.
    pub width: f32,
    /// `(byte column within the segment's original text, x)` at every grapheme boundary of the
    /// drawn part, ascending, ending with the end of the drawn part.
    cols: Vec<(u32, f32)>,
    /// The byte of `text` that each entry of `cols` starts at (same length as `cols`).
    display_at: Vec<u32>,
}

impl ShapedLine {
    fn empty() -> Self {
        Self {
            text: String::new(),
            width: 0.0,
            cols: vec![(0, 0.0)],
            display_at: vec![0],
        }
    }

    /// Length in bytes of the original text that was drawn (the part before
    /// `stopRenderingLineAfter`).
    fn original_len(&self) -> u32 {
        self.cols.last().map_or(0, |c| c.0)
    }

    /// The byte of the drawn text that the original byte column `col` falls in, rounded down to
    /// a grapheme start.
    fn display_byte(&self, col: u32) -> usize {
        let i = self.cols.partition_point(|&(c, _)| c <= col);
        if i == 0 {
            0
        } else {
            self.display_at[i - 1] as usize
        }
    }

    /// The byte column (within the segment's text) of the grapheme boundary nearest to `x`
    /// (relative to the segment's origin). The right half of a character picks the boundary
    /// after it.
    #[must_use]
    pub fn col_at(&self, x: f32) -> u32 {
        let i = self.cols.partition_point(|&(_, cx)| cx <= x);
        if i == 0 {
            return self.cols[0].0;
        }
        let (before_col, before_x) = self.cols[i - 1];
        match self.cols.get(i) {
            Some(&(after_col, after_x)) if after_x - x <= x - before_x => after_col,
            _ => before_col,
        }
    }

    /// The x (relative to the segment's origin) of the byte column `col` of the segment's
    /// text. A column past the drawn part is at the end of the drawn part.
    #[must_use]
    pub fn x_at(&self, col: u32) -> f32 {
        let i = self.cols.partition_point(|&(c, _)| c <= col);
        if i == 0 { 0.0 } else { self.cols[i - 1].1 }
    }
}

/// Shaped lines by (model line, hash of everything but the line number, segment start).
#[derive(Default)]
pub struct PaintCache {
    map: HashMap<(u32, u64, u32), Rc<ShapedLine>>,
    /// The guides of the last frame, keyed by (document version, first and last model line,
    /// cursor line, tab size).
    guides: Option<(GuidesKey, Rc<Guides>)>,
    /// Scratch for the spans of the line being shaped or drawn (reused, never reallocated per
    /// token).
    spans: Vec<(Range<usize>, SpanStyle)>,
    /// Lines shaped so far.
    shapes: u64,
}

type GuidesKey = (u64, u32, u32, Option<u32>, u32);

impl PaintCache {
    pub fn clear(&mut self) {
        self.guides = None;
        self.map.clear();
    }

    /// Lines shaped since the cache was created.
    #[must_use]
    pub fn shape_count(&self) -> u64 {
        self.shapes
    }

    /// Number of cached shaped lines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The model lines that have been shaped, ascending (for tests and diagnostics).
    #[must_use]
    pub fn model_lines(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.map.keys().map(|k| k.0).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// The family string used for shaping and drawing: exactly what `FontMetrics::measure` uses.
#[must_use]
pub fn font_family(options: &EditorOptions) -> &str {
    options
        .font_family
        .first()
        .map_or("monospace", String::as_str)
}

/// Shaping size in physical pixels, computed like the renderer does.
#[must_use]
#[allow(clippy::cast_possible_truncation)] // font sizes and scales are small
pub fn shaping_px(options: &EditorOptions, scale: f64) -> f32 {
    options.font_size as f32 * scale as f32
}

/// The tokens of `tokens` (flat `(start byte, metadata)` pairs) clipped to the byte range
/// `seg` of the model line, as `(start, end, metadata)` relative to `seg.start`. Empty clips
/// are left out.
fn token_ranges(tokens: &[u32], seg: Range<u32>) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
    let n = tokens.len() / 2;
    // The first token that ends after the segment starts, and stop at the first one that starts
    // at or after its end: the cost follows the segment, not the line.
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = usize::midpoint(lo, hi);
        if tokens[2 * mid] <= seg.start {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let first = lo.saturating_sub(1);
    (first..n)
        .take_while(move |&i| tokens[2 * i] < seg.end)
        .filter_map(move |i| {
            let start = tokens[2 * i].max(seg.start);
            let end = if i + 1 < n {
                tokens[2 * i + 2]
            } else {
                u32::MAX
            }
            .min(seg.end);
            (start < end).then(|| (start - seg.start, end - seg.start, tokens[2 * i + 1]))
        })
}

/// Hash of the segment's bold and italic runs (adjacent tokens with the same flags are one
/// run; plain runs are left out), the part of the styling that can change shaping.
fn font_runs_hash(tokens: &[u32], seg: Range<u32>, theme: &ColorTheme) -> u64 {
    let mut h = DefaultHasher::new();
    // (start, end, flags) of the run being collected
    let mut run: Option<(u32, u32, u8)> = None;
    for (start, end, meta) in token_ranges(tokens, seg) {
        let fs = theme.token_style(meta).1;
        let flags = u8::from(fs.bold()) << 1 | u8::from(fs.italic());
        match &mut run {
            Some((_, run_end, f)) if *f == flags => *run_end = end,
            _ => {
                if let Some(r @ (_, _, f)) = run.take()
                    && f != 0
                {
                    r.hash(&mut h);
                }
                run = Some((start, end, flags));
            }
        }
    }
    if let Some(r @ (_, _, f)) = run
        && f != 0
    {
        r.hash(&mut h);
    }
    h.finish()
}

/// The span style for a theme color and font style.
fn span_style(theme: &ColorTheme, metadata: u32) -> SpanStyle {
    let (color, fs) = theme.token_style(metadata);
    SpanStyle {
        color: render_color(color),
        bold: fs.bold(),
        italic: fs.italic(),
        underline: fs.underline(),
        strikethrough: fs.strikethrough(),
    }
}

/// Fills `out` with the spans of a drawn segment: its tokens (`tokens`, on the model line)
/// clipped to the byte range `seg` of that line, with `display_at` mapping a column of the
/// original text to a byte of the drawn text (`display_len` long). The spans are sorted,
/// contiguous and cover the whole drawn text; bytes no token covers get `default`.
fn push_spans(
    out: &mut Vec<(Range<usize>, SpanStyle)>,
    tokens: &[u32],
    seg: Range<u32>,
    display_len: usize,
    display_at: impl Fn(u32) -> usize,
    style_of: impl Fn(u32) -> SpanStyle,
    default: SpanStyle,
) {
    out.clear();
    let seg_len = seg.end - seg.start;
    let mut pos = 0usize;
    let push = |out: &mut Vec<(Range<usize>, SpanStyle)>, from: usize, to: usize, st| match out
        .last_mut()
    {
        Some((r, last)) if *last == st && r.end == from => r.end = to,
        _ => out.push((from..to, st)),
    };
    for (start, end, meta) in token_ranges(tokens, seg) {
        let ds = display_at(start).max(pos);
        let de = if end >= seg_len {
            display_len
        } else {
            display_at(end)
        };
        if de <= ds {
            continue;
        }
        if ds > pos {
            push(out, pos, ds, default);
        }
        push(out, ds, de, style_of(meta));
        pos = de;
    }
    if pos < display_len {
        push(out, pos, display_len, default);
    }
}

/// The tokens that style a segment while it is shaped.
struct ShapeRuns<'a> {
    tokens: &'a [u32],
    /// Byte of the model line where the segment's text starts.
    seg_start: u32,
    theme: &'a ColorTheme,
}

/// Expands tabs and cuts the text, shapes it as one styled run and records the column map.
#[allow(clippy::too_many_arguments, clippy::cast_possible_truncation)]
fn shape_segment(
    fonts: &mut Fonts,
    family: &str,
    px: f32,
    scale: f64,
    original: &str,
    start_visible: u32,
    tab_size: u32,
    runs: Option<&ShapeRuns<'_>>,
    spans: &mut Vec<(Range<usize>, SpanStyle)>,
) -> ShapedLine {
    if original.is_empty() {
        return ShapedLine::empty();
    }
    let tab = tab_size.max(1);
    let mut display = String::with_capacity(original.len());
    // (original byte, display byte) at every grapheme start, then the end.
    let mut map: Vec<(u32, usize)> = Vec::new();
    let mut vis = start_visible;
    for (b, g) in original.grapheme_indices(true) {
        map.push((b as u32, display.len()));
        let Some(c) = g.chars().next() else { continue };
        if c == '\t' {
            let n = tab - vis % tab;
            for _ in 0..n {
                display.push(' ');
            }
            vis += n;
        } else {
            display.push_str(g);
            vis = columns::advance(c, vis, tab);
        }
    }
    map.push((original.len() as u32, display.len()));

    // Colors do not matter for shaping, only the bold and italic runs.
    let plain = SpanStyle::new(Color::TRANSPARENT);
    let (tokens, seg_start) = runs
        .as_ref()
        .map_or((&[][..], 0), |r| (r.tokens, r.seg_start));
    push_spans(
        spans,
        tokens,
        seg_start..seg_start + original.len() as u32,
        display.len(),
        |col| {
            let i = map.partition_point(|&(ob, _)| ob <= col);
            if i == 0 { 0 } else { map[i - 1].1 }
        },
        |meta| runs.map_or(plain, |r| span_style(r.theme, meta)),
        plain,
    );
    let clusters = fonts.shape_clusters_styled(&display, family, px, spans);
    let mut starts: Vec<(usize, f32)> = clusters.iter().map(|c| (c.start, c.x)).collect();
    starts.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let end_x = clusters.iter().map(|c| c.x + c.w).fold(0.0_f32, f32::max);
    let s = scale as f32;
    let x_of = |d: usize| -> f32 {
        if d >= display.len() {
            return end_x / s;
        }
        let i = starts.partition_point(|&(st, _)| st <= d);
        if i == 0 { 0.0 } else { starts[i - 1].1 / s }
    };
    let cols = map.iter().map(|&(ob, db)| (ob, x_of(db))).collect();
    let display_at = map.iter().map(|&(_, db)| db as u32).collect();
    ShapedLine {
        text: display,
        width: end_x / s,
        cols,
        display_at,
    }
}

/// The model line, byte span, wrap indent (visible columns) and shaped text of view line `v`,
/// using the cache.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shaped_view_line(
    fonts: &mut Fonts,
    cache: &mut PaintCache,
    view: &dyn ViewModel,
    buf: &nuce_text::TextBuffer,
    options: &EditorOptions,
    scale: f64,
    (family, px): (&str, f32),
    v: u32,
    syntax: Option<Syntax<'_>>,
) -> (u32, Range<u32>, u32, Rc<ShapedLine>) {
    let tab = options.tab_size;
    let limit = options.stop_rendering_line_after;
    let (model_line, span) = view.view_line_span(buf, v);
    let first = span.start == 0;
    let indent = if first {
        0
    } else {
        view.view_line_indent(buf, v)
    };
    let cap_end = if limit < 0 {
        span.end
    } else {
        span.end.min(
            span.start
                .saturating_add(u32::try_from(limit).unwrap_or(0).saturating_mul(4)),
        )
    };
    let mut text = buf.text_in_range(TextRange::new(
        Position::new(model_line, span.start),
        Position::new(model_line, cap_end),
    ));
    if limit >= 0 {
        let keep = usize::try_from(limit).unwrap_or(0);
        if let Some((limit_byte, _)) = text.char_indices().nth(keep) {
            // cut on a grapheme boundary at or before the character limit
            let cut = text
                .grapheme_indices(true)
                .map(|(b, _)| b)
                .take_while(|&b| b <= limit_byte)
                .last()
                .unwrap_or(0);
            text.truncate(cut);
        }
    }
    let shaped = if text.is_empty() {
        Rc::new(ShapedLine::empty())
    } else {
        let runs = syntax.map(|s| ShapeRuns {
            tokens: s.tokens.line_tokens(model_line).0,
            seg_start: span.start,
            theme: s.theme,
        });
        let seg = span.start..span.start + u32::try_from(text.len()).unwrap_or(u32::MAX);
        let font_runs = runs
            .as_ref()
            .map_or(0, |r| font_runs_hash(r.tokens, seg, r.theme));
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        (indent, tab, font_runs).hash(&mut h);
        let key = (model_line, h.finish(), span.start);
        if let Some(hit) = cache.map.get(&key) {
            hit.clone()
        } else {
            if cache.map.len() >= CACHE_LIMIT {
                cache.map.clear();
            }
            cache.shapes += 1;
            let s = Rc::new(shape_segment(
                fonts,
                family,
                px,
                scale,
                &text,
                indent,
                tab,
                runs.as_ref(),
                &mut cache.spans,
            ));
            cache.map.insert(key, s.clone());
            s
        }
    };
    (model_line, span, indent, shaped)
}

/// Everything [`build_scene`] reads.
pub struct PaintParams<'a> {
    pub fonts: &'a mut Fonts,
    pub doc: &'a Document,
    pub cursors: &'a Cursors,
    pub view: &'a dyn ViewModel,
    pub options: &'a EditorOptions,
    pub metrics: &'a FontMetrics,
    pub layout: &'a LayoutInfo,
    pub colors: &'a EditorColors,
    pub scroll: &'a mut ScrollState,
    pub scale: f64,
    pub focused: bool,
    /// The blink phase is on (only meaningful when `focused`).
    pub cursor_visible: bool,
    pub pointer: PointerUi,
    pub goto: &'a GotoState,
    pub cache: &'a mut PaintCache,
    /// Distance from a line box's vertical center to the text baseline, logical pixels.
    pub baseline_offset: f64,
    /// The document's tokens (`None`: every line is drawn in `editor.foreground`).
    pub tokens: Option<&'a TokenizedDocument>,
    pub theme: &'a ColorTheme,
}

/// One visible view line, ready to draw.
struct VisibleLine {
    view_line: u32,
    model_line: u32,
    span: Range<u32>,
    /// Top of the line box in editor coordinates.
    y: f64,
    /// Where the line's text starts (content origin, scroll and wrap indent applied).
    x0: f64,
    shaped: Rc<ShapedLine>,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    #[allow(clippy::cast_possible_truncation)] // pixel coordinates fit f32
    Rect::new(x as f32, y as f32, w as f32, h as f32)
}

/// The label of a line number, or `None` for no number (VS Code
/// `LineNumbersOverlay._getLineRenderLineNumber`). `model_line` is 0-based.
#[must_use]
pub fn line_number_label(
    mode: LineNumbers,
    model_line: u32,
    cursor_line: u32,
    line_count: u32,
) -> Option<String> {
    let number = model_line + 1;
    match mode {
        LineNumbers::Off => None,
        LineNumbers::On => Some(number.to_string()),
        LineNumbers::Relative => {
            let diff = model_line.abs_diff(cursor_line);
            Some(if diff == 0 { number } else { diff }.to_string())
        }
        LineNumbers::Interval => {
            (model_line == cursor_line || number.is_multiple_of(10) || number == line_count)
                .then(|| number.to_string())
        }
    }
}

/// The width of a cursor bar (VS Code `ViewCursor`): `cursorWidth` capped at the typical
/// halfwidth character width, or 2 when `cursorWidth` is 0.
#[must_use]
pub fn cursor_bar_width(options: &EditorOptions, metrics: &FontMetrics) -> f64 {
    if options.cursor_width > 0.0 {
        options.cursor_width.min(metrics.typical_halfwidth)
    } else {
        DEFAULT_CURSOR_WIDTH
    }
}

/// The lengths of the vertical and horizontal scrollbar tracks.
#[must_use]
pub fn scrollbar_tracks(scroll: &ScrollState, layout: &LayoutInfo) -> (f64, f64) {
    let v_visible = scroll.vertical_scrollbar_visible();
    let h_visible = scroll.horizontal_scrollbar_visible();
    let vertical = layout.height
        - if h_visible {
            HORIZONTAL_SCROLLBAR_HEIGHT
        } else {
            0.0
        };
    let horizontal = layout.content_width
        - if v_visible {
            VERTICAL_SCROLLBAR_WIDTH
        } else {
            0.0
        };
    (vertical.max(0.0), horizontal.max(0.0))
}

fn slider_color(colors: &EditorColors, state: SliderState) -> Color {
    match state {
        SliderState::Normal => colors.slider,
        SliderState::Hover => colors.slider_hover,
        SliderState::Active => colors.slider_active,
    }
}

/// Builds the scene for the current viewport. Tracks the widest line painted in the scroll
/// state.
#[allow(clippy::too_many_lines)] // one pass over the draw order is clearer than many small calls
pub fn build_scene(p: PaintParams<'_>) -> Scene {
    let PaintParams {
        fonts,
        doc,
        cursors,
        view,
        options,
        metrics,
        layout,
        colors,
        scroll,
        scale,
        focused,
        cursor_visible,
        pointer,
        goto,
        cache,
        baseline_offset,
        tokens,
        theme,
    } = p;
    let syntax = tokens.map(|tokens| Syntax { tokens, theme });
    let buf = doc.buffer();
    let lh = metrics.line_height;
    let top = scroll.top();
    let left = scroll.left();
    let content_left = layout.content_left;
    let family = font_family(options).to_owned();
    let px = shaping_px(options, scale);
    #[allow(clippy::cast_possible_truncation)] // font sizes are small
    let text_style = TextStyle::new(family.clone(), options.font_size as f32, colors.foreground);
    let wrapping = options.word_wrap != crate::options::WordWrap::Off;
    let tab = options.tab_size;

    let mut scene = Scene::new(colors.background);

    // --- visible lines, shaped ---
    let count = view.view_line_count(buf);
    let range = visible_view_lines(top, layout.height, lh, count);
    let mut lines: Vec<VisibleLine> = Vec::with_capacity(range.len());
    for v in range.clone() {
        let (model_line, span, indent, shaped) = shaped_view_line(
            fonts,
            cache,
            view,
            buf,
            options,
            scale,
            (&family, px),
            v,
            syntax,
        );
        let indent_x = f64::from(indent) * metrics.space_width;
        if !wrapping {
            scroll.note_line_width(indent_x + f64::from(shaped.width));
        }
        lines.push(VisibleLine {
            view_line: v,
            model_line,
            span,
            y: f64::from(v) * lh - top,
            x0: content_left - left + indent_x,
            shaped,
        });
    }
    let first_view = range.start;
    let line_at = |view_line: u32| -> Option<&VisibleLine> {
        view_line
            .checked_sub(first_view)
            .and_then(|i| lines.get(i as usize))
    };

    let selections = doc.selections().as_slice();
    let primary = doc.selections().primary();
    let view_positions = cursors.view_positions(doc, view);
    let all_empty = selections.iter().all(nuce_text::Selection::is_empty);

    // --- current line: background on every view line of the cursor's model line, border
    // only around the view line that holds the cursor ---
    if options.render_line_highlight == RenderLineHighlight::Line && all_empty {
        let fill = colors.line_highlight_fill(focused);
        if fill.is_some() || colors.line_highlight_border.is_some() {
            // View-overlay layer: starts at the scrolled content origin, as wide as the content.
            let width = scroll.scroll_width().max(layout.content_width);
            let region = |l: &VisibleLine| rect(content_left - left, l.y, width, lh);
            if let Some(fill) = fill {
                let mut cursor_lines: Vec<u32> = selections.iter().map(|s| s.active.line).collect();
                cursor_lines.sort_unstable();
                cursor_lines.dedup();
                for l in &lines {
                    if cursor_lines.binary_search(&l.model_line).is_ok() {
                        scene.rect(region(l), fill);
                    }
                }
            }
            if let Some(border) = colors.line_highlight_border {
                let mut rows: Vec<u32> = view_positions
                    .iter()
                    .map(|vp| vp.line)
                    .filter(|v| range.contains(v))
                    .collect();
                rows.sort_unstable();
                rows.dedup();
                for row in rows {
                    if let Some(l) = line_at(row) {
                        scene.border(region(l), colors.line_highlight_border_width, border);
                    }
                }
            }
        }
    }

    // --- Go to Line range highlight ---
    if goto.open
        && let Some(pos) = goto.preview
    {
        for l in lines.iter().filter(|l| l.model_line == pos.line) {
            scene.rect(
                rect(content_left, l.y, layout.content_width, lh),
                colors.range_highlight,
            );
        }
    }

    // --- selections ---
    let selection_color = if focused {
        colors.selection
    } else {
        colors.inactive_selection
    };
    let line_break_extension = metrics.typical_halfwidth.max(1.0 / scale);
    for sel in selections.iter().filter(|s| !s.is_empty()) {
        let (start, end) = (sel.start(), sel.end());
        let from = lines.partition_point(|l| l.model_line < start.line);
        for l in lines[from..]
            .iter()
            .take_while(|l| l.model_line <= end.line)
        {
            let from_col = if l.model_line == start.line {
                start.column.max(l.span.start)
            } else {
                l.span.start
            };
            let (to_col, continues) = if l.model_line == end.line {
                (end.column.min(l.span.end), false)
            } else {
                (l.span.end, l.span.end >= buf.line_len(l.model_line))
            };
            if from_col > to_col || (from_col == to_col && !continues) {
                continue;
            }
            let x_from = l.x0 + f64::from(l.shaped.x_at(from_col - l.span.start));
            let mut x_to = l.x0 + f64::from(l.shaped.x_at(to_col - l.span.start));
            if continues {
                x_to += line_break_extension;
            }
            scene.rect(rect(x_from, l.y, x_to - x_from, lh), selection_color);
        }
    }

    // --- indent guides ---
    if options.guides_indentation
        && let (Some(first), Some(last)) = (lines.first(), lines.last())
    {
        let cursor_line = options
            .guides_highlight_active_indentation
            .then_some(primary.active.line);
        let key = (
            doc.version_id(),
            first.model_line,
            last.model_line,
            cursor_line,
            tab,
        );
        let guides = match &cache.guides {
            Some((k, g)) if *k == key => g.clone(),
            _ => {
                let g = Rc::new(Guides::compute(
                    buf,
                    first.model_line,
                    last.model_line,
                    tab,
                    cursor_line,
                ));
                cache.guides = Some((key, g.clone()));
                g
            }
        };
        let tab_width = f64::from(tab) * metrics.space_width;
        for l in &lines {
            let level = guides.level(l.model_line);
            let continuation_indent = if l.span.start == 0 {
                None
            } else {
                Some(view.view_line_indent(buf, l.view_line))
            };
            let active = guides.active_level(l.model_line);
            for k in 1..=level {
                let column = (k - 1) * tab;
                if continuation_indent.is_some_and(|ind| column >= ind) {
                    break;
                }
                let color = if active == Some(k) {
                    colors.indent_guide_active
                } else {
                    colors.indent_guide
                };
                let x = content_left - left + f64::from(k - 1) * tab_width;
                scene.rect(rect(x, l.y, 1.0, lh), color);
            }
        }
    }

    // --- text ---
    let plain = SpanStyle::new(colors.foreground);
    for l in &lines {
        if l.shaped.text.is_empty() || l.x0 + f64::from(l.shaped.width) <= content_left {
            continue;
        }
        let baseline = l.y + lh / 2.0 + baseline_offset;
        let line_tokens = tokens.map_or(&[][..], |t| t.line_tokens(l.model_line).0);
        let seg_start = l.span.start;
        push_spans(
            &mut cache.spans,
            line_tokens,
            seg_start..seg_start + l.shaped.original_len(),
            l.shaped.text.len(),
            |col| l.shaped.display_byte(col),
            |meta| span_style(theme, meta),
            plain,
        );
        #[allow(clippy::cast_possible_truncation)]
        scene.styled_text(
            l.x0 as f32,
            baseline as f32,
            &l.shaped.text,
            &family,
            text_style.size,
            &cache.spans,
        );
    }

    // Text and decorations scrolled sideways must not show in the gutter.
    if left > 0.0 {
        scene.rect(
            rect(0.0, 0.0, content_left, layout.height),
            colors.background,
        );
    }

    // --- line numbers ---
    if options.line_numbers != LineNumbers::Off {
        let cursor_line = primary.active.line;
        let line_count = buf.line_count();
        let right = layout.line_numbers_left + layout.line_numbers_width;
        let number_style_for =
            |color: Color| TextStyle::new(family.clone(), text_style.size, color);
        for l in &lines {
            if view.line_number(buf, l.view_line).is_none() {
                continue;
            }
            let Some(label) =
                line_number_label(options.line_numbers, l.model_line, cursor_line, line_count)
            else {
                continue;
            };
            let width: f32 = fonts.glyph_advances(&label, &family, px).iter().sum();
            let x = right - f64::from(width) / scale;
            let color = if l.model_line == cursor_line {
                colors.line_number_active
            } else {
                colors.line_number
            };
            let baseline = l.y + lh / 2.0 + baseline_offset;
            #[allow(clippy::cast_possible_truncation)]
            scene.text(x as f32, baseline as f32, &label, &number_style_for(color));
        }
    }

    // --- cursors ---
    if focused && cursor_visible {
        let bar = cursor_bar_width(options, metrics);
        for vp in &view_positions {
            let Some(l) = line_at(vp.line) else { continue };
            let caret = f64::from(l.shaped.x_at(vp.column));
            let x = l.x0 + caret;
            if x < content_left {
                continue;
            }
            // VS Code `ViewCursor` paddingLeft: a bar of 2+ px straddles the character boundary
            let shift = if bar >= 2.0 && caret >= 1.0 { 1.0 } else { 0.0 };
            scene.rect(rect(x - shift, l.y, bar, lh), colors.cursor);
        }
    }

    // --- scrollbar sliders ---
    let (v_track, h_track) = scrollbar_tracks(scroll, layout);
    if scroll.vertical_scrollbar_visible()
        && (pointer.over_editor || pointer.vertical_slider == SliderState::Active)
    {
        let s = scroll.vertical_slider(v_track);
        scene.rect(
            rect(
                layout.width - VERTICAL_SCROLLBAR_WIDTH,
                s.position(top),
                VERTICAL_SCROLLBAR_WIDTH,
                s.length(),
            ),
            slider_color(colors, pointer.vertical_slider),
        );
    }
    if scroll.horizontal_scrollbar_visible()
        && (pointer.over_editor || pointer.horizontal_slider == SliderState::Active)
    {
        let s = scroll.horizontal_slider(h_track);
        scene.rect(
            rect(
                content_left + s.position(left),
                layout.height - HORIZONTAL_SCROLLBAR_HEIGHT,
                s.length(),
                HORIZONTAL_SCROLLBAR_HEIGHT,
            ),
            slider_color(colors, pointer.horizontal_slider),
        );
    }

    // --- Go to Line box ---
    if goto.open {
        paint_goto_box(
            &mut scene,
            fonts,
            goto,
            &GotoPaint {
                family: &family,
                px,
                scale,
                text_style: &text_style,
                colors,
                box_colors: GotoBoxColors::from_theme(theme),
                line_height: lh,
                width: layout.width,
                baseline_offset,
            },
        );
    }
    scene
}

struct GotoPaint<'a> {
    family: &'a str,
    px: f32,
    scale: f64,
    text_style: &'a TextStyle,
    colors: &'a EditorColors,
    box_colors: GotoBoxColors,
    line_height: f64,
    width: f64,
    baseline_offset: f64,
}

/// The interim Go to Line box: a bordered box at the top center with the typed text and a
/// caret.
fn paint_goto_box(scene: &mut Scene, fonts: &mut Fonts, goto: &GotoState, g: &GotoPaint<'_>) {
    let box_colors = g.box_colors;
    let box_w = (g.width - 20.0).clamp(100.0, 500.0);
    let box_h = g.line_height + 20.0;
    let (x, y) = (((g.width - box_w) / 2.0).max(0.0), 6.0);
    scene.rect_with_border(
        rect(x, y, box_w, box_h),
        box_colors.background,
        1.0,
        box_colors.border,
    );
    let (ix, iy, iw, ih) = (x + 6.0, y + 6.0, box_w - 12.0, g.line_height + 8.0);
    scene.rect_with_border(
        rect(ix, iy, iw, ih),
        box_colors.input_background,
        1.0,
        box_colors.input_border,
    );
    let tx = ix + 6.0;
    let baseline = iy + ih / 2.0 + g.baseline_offset;
    if !goto.text.is_empty() {
        let style = TextStyle::new(
            g.family.to_owned(),
            g.text_style.size,
            box_colors.input_foreground,
        );
        #[allow(clippy::cast_possible_truncation)]
        scene.text(tx as f32, baseline as f32, &goto.text, &style);
    }
    let width: f32 = if goto.text.is_empty() {
        0.0
    } else {
        fonts
            .glyph_advances(&goto.text, g.family, g.px)
            .iter()
            .sum()
    };
    scene.rect(
        rect(
            tx + f64::from(width) / g.scale,
            iy + 4.0,
            1.0,
            g.line_height,
        ),
        g.colors.cursor,
    );
}
