//! Scene tests: `Editor::paint` output inspected as draw commands (no GPU).

#![allow(
    clippy::float_cmp,
    clippy::many_single_char_names,
    clippy::cast_precision_loss,
    clippy::format_collect,
    clippy::similar_names
)]

mod common;

use common::{borders, editor, fills, fonts, lines_text, options, texts, texts_in};
use nuce_editor::{EditorOptions, LineNumbers, SliderState, WordWrap};
use nuce_render::{Color, Fonts, Scene};
use nuce_text::{Position, Selection};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const SIZE: (f64, f64) = (800.0, 400.0);

fn paint(e: &mut nuce_editor::Editor, f: &mut Fonts) -> Scene {
    e.paint(f, Instant::now()).scene
}

fn set_cursor(e: &mut nuce_editor::Editor, line: u32, col: u32) {
    e.document_mut()
        .set_selections(&[Selection::cursor(Position::new(line, col))], 0);
}

fn set_selection(e: &mut nuce_editor::Editor, a: (u32, u32), b: (u32, u32)) {
    e.document_mut().set_selections(
        &[Selection::new(
            Position::new(a.0, a.1),
            Position::new(b.0, b.1),
        )],
        0,
    );
}

/// The numbers in the gutter by line row: `(label, color)`.
fn gutter(scene: &Scene, e: &nuce_editor::Editor) -> BTreeMap<u32, (String, Color)> {
    let lh = e.metrics().line_height;
    let cl = e.layout().content_left;
    let c = e.colors();
    texts(scene)
        .into_iter()
        .filter(|t| t.x < cl && (t.color == c.line_number || t.color == c.line_number_active))
        .map(|t| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let row = (t.baseline / lh).floor() as u32;
            (row, (t.text, t.color))
        })
        .collect()
}

fn labels(g: &BTreeMap<u32, (String, Color)>) -> Vec<(u32, &str)> {
    g.iter().map(|(r, (s, _))| (*r, s.as_str())).collect()
}

// --- viewport-only text rendering ---

// spec: editor-view/viewport-only-text-rendering
#[test]
fn only_visible_lines_are_drawn() {
    let mut f = fonts();
    let text: String = (0..1_000_000).map(|i| format!("l{i}\n")).collect();
    let mut e = editor(&text, options(), (800.0, 800.0), 1.0, &mut f);
    let lh = e.metrics().line_height;
    let warm = e.shaped_model_lines();
    e.scroll_mut().set_top(500_000.0 * lh);
    let scene = paint(&mut e, &mut f);
    let fg = e.colors().foreground;
    let drawn: Vec<String> = texts_in(&scene, fg, e.layout().content_left)
        .into_iter()
        .map(|t| t.text)
        .collect();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = (800.0 / lh).ceil() as u32;
    if lh == 19.0 {
        assert_eq!(count, 43);
    }
    let expected: Vec<String> = (500_000..500_000 + count)
        .map(|i| format!("l{i}"))
        .collect();
    assert_eq!(drawn, expected);
    // no other line was shaped: the cache gained exactly the visible lines
    let after = e.shaped_model_lines();
    let new: Vec<u32> = after
        .iter()
        .copied()
        .filter(|l| !warm.contains(l))
        .collect();
    assert_eq!(new, (500_000..500_000 + count).collect::<Vec<_>>());
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn tabs_expand_to_tab_stops() {
    let mut f = fonts();
    let mut e = editor("a\tb", options(), SIZE, 1.0, &mut f);
    set_cursor(&mut e, 0, 2); // before `b`
    let scene = paint(&mut e, &mut f);
    let cl = e.layout().content_left;
    let sw = e.metrics().space_width;
    let fg = e.colors().foreground;
    let line = texts_in(&scene, fg, cl);
    assert_eq!(line.len(), 1);
    assert_eq!(
        line[0].text, "a   b",
        "the tab is drawn as spaces up to the tab stop"
    );
    assert!((line[0].x - cl).abs() < 1e-3);
    // `b` is at visible column 4: the cursor placed before it is at contentLeft + 4 spaces
    let cursor = fills(&scene, e.colors().cursor);
    assert_eq!(cursor.len(), 1);
    assert!(
        (cursor[0].x - (cl + 4.0 * sw - 1.0)).abs() < 0.01,
        "{} vs {}",
        cursor[0].x,
        cl + 4.0 * sw - 1.0
    );
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn long_lines_stop_rendering() {
    let mut f = fonts();
    let long = "x".repeat(50_000);
    let mut e = editor(&long, options(), SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let fg = e.colors().foreground;
    let drawn = texts_in(&scene, fg, e.layout().content_left);
    assert_eq!(drawn.len(), 1);
    assert_eq!(drawn[0].text.chars().count(), 10_000);

    // -1 means no limit
    let o = EditorOptions {
        stop_rendering_line_after: -1,
        ..options()
    };
    let mut e = editor(&"x".repeat(12_000), o, SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let drawn = texts_in(&scene, fg, e.layout().content_left);
    assert_eq!(drawn[0].text.chars().count(), 12_000);
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn text_starts_at_content_left_minus_scroll_left_and_is_vertically_centered() {
    let mut f = fonts();
    let mut e = editor("hello\nworld", options(), SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let (cl, lh) = (e.layout().content_left, e.metrics().line_height);
    let fg = e.colors().foreground;
    let t = texts_in(&scene, fg, cl);
    assert_eq!(t.len(), 2);
    for (i, line) in t.iter().enumerate() {
        assert!((line.x - cl).abs() < 1e-3);
        // the baseline is inside its line box, below the middle (descenders fit under it)
        let top = i as f64 * lh;
        assert!(line.baseline > top + lh / 2.0 && line.baseline < top + lh);
    }
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn the_shaped_line_cache_is_bounded() {
    let mut f = fonts();
    let mut e = editor(
        &lines_text(2000),
        options(),
        (800.0, 520.0 * 19.0),
        1.0,
        &mut f,
    );
    let scene = paint(&mut e, &mut f);
    let fg = e.colors().foreground;
    assert!(texts_in(&scene, fg, e.layout().content_left).len() >= 500);
    assert!(e.shaped_model_lines().len() <= 512);
}

#[test]
fn wrapped_continuation_segments_start_at_the_wrap_indent() {
    let mut f = fonts();
    let o = EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..options()
    };
    let mut e = editor("    aaaa bbbb cccc", o, SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let (cl, sw) = (e.layout().content_left, e.metrics().space_width);
    let fg = e.colors().foreground;
    let t = texts_in(&scene, fg, cl);
    assert!(t.len() >= 2, "{t:?}");
    assert!((t[0].x - cl).abs() < 1e-3);
    assert!((t[1].x - (cl + 4.0 * sw)).abs() < 1e-3, "{} {}", t[1].x, cl);
}

#[test]
fn scale_does_not_change_logical_positions() {
    let mut f = fonts();
    let mut e = editor("abcdef", options(), SIZE, 2.0, &mut f);
    set_cursor(&mut e, 0, 3);
    let scene = paint(&mut e, &mut f);
    let (cl, sw) = (e.layout().content_left, e.metrics().space_width);
    let cursor = fills(&scene, e.colors().cursor);
    assert!((cursor[0].x - (cl + 3.0 * sw - 1.0)).abs() < 0.1);
}

// --- line numbers ---

// spec: editor-view/line-numbers
#[test]
fn plain_line_numbers_are_right_aligned() {
    let mut f = fonts();
    let mut e = editor(&lines_text(12), options(), SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let g = gutter(&scene, &e);
    assert_eq!(g[&0].0, "1");
    assert_eq!(g[&9].0, "10");
    let right = e.layout().line_numbers_left + e.layout().line_numbers_width;
    for t in texts(&scene)
        .into_iter()
        .filter(|t| t.x < e.layout().content_left)
    {
        let w: f32 = f
            .glyph_advances(&t.text, &e.options().font_family[0], 14.0)
            .iter()
            .sum();
        assert!((t.x + f64::from(w) - right).abs() < 0.01, "{}", t.text);
    }
}

// spec: editor-view/line-numbers
#[test]
fn relative_line_numbers() {
    let mut f = fonts();
    let o = EditorOptions {
        line_numbers: LineNumbers::Relative,
        ..options()
    };
    let mut e = editor(&lines_text(10), o, SIZE, 1.0, &mut f);
    set_cursor(&mut e, 4, 0);
    let scene = paint(&mut e, &mut f);
    let g = gutter(&scene, &e);
    assert_eq!(g[&2].0, "2");
    assert_eq!(g[&4].0, "5");
    assert_eq!(g[&7].0, "3");
}

// spec: editor-view/line-numbers
#[test]
fn interval_line_numbers() {
    let mut f = fonts();
    let o = EditorOptions {
        line_numbers: LineNumbers::Interval,
        ..options()
    };
    let text: String = (0..25).map(|i| format!("l{i}\n")).collect::<String>();
    let text = text.trim_end().to_owned();
    let mut e = editor(&text, o, (800.0, 600.0), 1.0, &mut f);
    set_cursor(&mut e, 2, 0);
    let scene = paint(&mut e, &mut f);
    let g = gutter(&scene, &e);
    assert_eq!(
        labels(&g),
        vec![(2, "3"), (9, "10"), (19, "20"), (24, "25")]
    );
}

// spec: editor-view/line-numbers
#[test]
fn off_draws_no_numbers() {
    let mut f = fonts();
    let o = EditorOptions {
        line_numbers: LineNumbers::Off,
        ..options()
    };
    let mut e = editor(&lines_text(5), o, SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let cl = e.layout().content_left;
    assert!(texts(&scene).iter().all(|t| t.x >= cl));
}

// spec: editor-view/line-numbers
#[test]
fn wrapped_continuation_has_no_number_in_the_scene() {
    let mut f = fonts();
    let o = EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..options()
    };
    let mut e = editor("aaaa bbbb cccc dddd eeee ffff\nnext", o, SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let g = gutter(&scene, &e);
    let fg = e.colors().foreground;
    let rows = texts_in(&scene, fg, e.layout().content_left).len();
    assert!(
        rows >= 4,
        "line 0 wraps into three rows plus `next`: {rows}"
    );
    let l = labels(&g);
    assert_eq!(l.first(), Some(&(0, "1")));
    assert_eq!(l.len(), 2, "{l:?}");
    assert_eq!(l[1].1, "2");
    assert!(l[1].0 >= 3, "`2` follows the three rows of line 1");
}

// spec: editor-view/line-numbers
#[test]
fn active_line_number_color() {
    let mut f = fonts();
    let mut e = editor(&lines_text(8), options(), SIZE, 1.0, &mut f);
    e.document_mut().set_selections(
        &[
            Selection::cursor(Position::new(2, 0)),
            Selection::cursor(Position::new(5, 0)),
        ],
        0,
    );
    let scene = paint(&mut e, &mut f);
    let g = gutter(&scene, &e);
    let c = e.colors();
    assert_eq!(g[&2], ("3".to_owned(), c.line_number_active));
    assert_eq!(g[&5], ("6".to_owned(), c.line_number));
}

// --- cursor rendering and blinking ---

fn cursor_rects(scene: &Scene, e: &nuce_editor::Editor) -> Vec<common::R> {
    fills(scene, e.colors().cursor)
}

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn cursor_bar_geometry() {
    let mut f = fonts();
    let mut e = editor("", options(), SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let (cl, lh) = (e.layout().content_left, e.metrics().line_height);
    let c = cursor_rects(&scene, &e);
    assert_eq!(c.len(), 1);
    assert_eq!((c[0].x, c[0].y, c[0].w, c[0].h), (cl, 0.0, 2.0, lh));
}

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn cursor_bar_straddles_the_character_boundary() {
    let mut f = fonts();
    let mut e = editor("abcdef", options(), SIZE, 1.0, &mut f);
    let (cl, sw) = (e.layout().content_left, e.metrics().space_width);
    set_cursor(&mut e, 0, 0);
    let scene = paint(&mut e, &mut f);
    let c = cursor_rects(&scene, &e);
    assert_eq!((c[0].x, c[0].w), (cl, 2.0), "column 0: no shift");
    set_cursor(&mut e, 0, 3);
    let scene = paint(&mut e, &mut f);
    let c = cursor_rects(&scene, &e);
    assert!((c[0].x - (cl + 3.0 * sw - 1.0)).abs() < 0.01);
    assert_eq!(c[0].w, 2.0, "the width is unchanged");

    // a 1 px bar is not shifted
    let o = EditorOptions {
        cursor_width: 1.0,
        ..options()
    };
    let mut e = editor("abcdef", o, SIZE, 1.0, &mut f);
    set_cursor(&mut e, 0, 3);
    let scene = paint(&mut e, &mut f);
    assert!((cursor_rects(&scene, &e)[0].x - (cl + 3.0 * sw)).abs() < 0.01);
}

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn cursor_width_option_is_capped_at_the_typical_character_width() {
    let mut f = fonts();
    let o = EditorOptions {
        cursor_width: 3.0,
        ..options()
    };
    let mut e = editor("ab", o, SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    assert_eq!(cursor_rects(&scene, &e)[0].w, 3.0);

    let o = EditorOptions {
        cursor_width: 50.0,
        ..options()
    };
    let mut e = editor("ab", o, SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let hw = e.metrics().typical_halfwidth;
    assert_eq!(cursor_rects(&scene, &e)[0].w, hw);
}

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn every_cursor_is_drawn_at_the_active_end() {
    let mut f = fonts();
    let mut e = editor("abcd\nefgh", options(), SIZE, 1.0, &mut f);
    e.document_mut().set_selections(
        &[
            Selection::new(Position::new(0, 0), Position::new(0, 2)),
            Selection::cursor(Position::new(1, 3)),
        ],
        0,
    );
    let scene = paint(&mut e, &mut f);
    let (cl, sw, lh) = (
        e.layout().content_left,
        e.metrics().space_width,
        e.metrics().line_height,
    );
    let c = cursor_rects(&scene, &e);
    assert_eq!(c.len(), 2);
    assert!((c[0].x - (cl + 2.0 * sw - 1.0)).abs() < 0.01 && c[0].y == 0.0);
    assert!((c[1].x - (cl + 3.0 * sw - 1.0)).abs() < 0.01 && c[1].y == lh);
}

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn blink_timing() {
    let mut f = fonts();
    let mut e = editor(&lines_text(3), options(), SIZE, 1.0, &mut f);
    let t0 = Instant::now();
    set_cursor(&mut e, 1, 0); // a cursor move
    e.tick(t0);
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    for (ms, visible) in [
        (0, true),
        (499, true),
        (500, false),
        (999, false),
        (1000, true),
        (1499, true),
        (1500, false),
        (1999, false),
    ] {
        let scene = e.paint(&mut f, at(ms)).scene;
        assert_eq!(
            !cursor_rects(&scene, &e).is_empty(),
            visible,
            "cursor at {ms} ms"
        );
    }
    // the redraws the editor asks for in those 2 seconds
    let mut wakeups = Vec::new();
    e.tick(t0);
    while let Some(w) = e.next_wakeup() {
        if w >= at(2000) {
            break;
        }
        wakeups.push(w);
        e.tick(w);
    }
    assert_eq!(wakeups, vec![at(500), at(1000), at(1500)]);
    assert!(wakeups.len() <= 4);
}

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn typing_restarts_the_blink() {
    let mut f = fonts();
    let mut e = editor("ab", options(), SIZE, 1.0, &mut f);
    let t0 = Instant::now();
    e.tick(t0);
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let hidden = e.paint(&mut f, at(700)).scene;
    assert!(cursor_rects(&hidden, &e).is_empty(), "hidden phase");
    e.document_mut().type_text("x");
    let shown = e.paint(&mut f, at(700)).scene;
    assert!(!cursor_rects(&shown, &e).is_empty(), "typing shows it");
    let still = e.paint(&mut f, at(1199)).scene;
    assert!(!cursor_rects(&still, &e).is_empty(), "visible for 500 ms");
    let gone = e.paint(&mut f, at(1200)).scene;
    assert!(cursor_rects(&gone, &e).is_empty());
    assert_eq!(e.next_wakeup(), Some(at(1700)));
}

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn unfocused_editor_has_no_cursor_and_no_wakeups() {
    let mut f = fonts();
    let mut e = editor("ab", options(), SIZE, 1.0, &mut f);
    assert!(e.next_wakeup().is_some(), "focused editors blink");
    e.set_focus(false);
    let r = e.paint(&mut f, Instant::now());
    assert!(cursor_rects(&r.scene, &e).is_empty());
    assert_eq!(e.next_wakeup(), None);
    assert!(!r.needs_redraw);
    // regaining focus shows the cursor again
    e.set_focus(true);
    let r = e.paint(&mut f, Instant::now());
    assert!(!cursor_rects(&r.scene, &e).is_empty());
}

// --- selection rendering ---

// spec: editor-view/selection-rendering
#[test]
fn single_line_selection_rectangle() {
    let mut f = fonts();
    let mut e = editor("hello", options(), SIZE, 1.0, &mut f);
    set_selection(&mut e, (0, 1), (0, 4));
    let scene = paint(&mut e, &mut f);
    let (cl, sw, lh) = (
        e.layout().content_left,
        e.metrics().space_width,
        e.metrics().line_height,
    );
    let sel = fills(&scene, e.colors().selection);
    assert_eq!(sel.len(), 1);
    assert!((sel[0].x - (cl + sw)).abs() < 0.01);
    assert!((sel[0].right() - (cl + 4.0 * sw)).abs() < 0.01);
    assert_eq!((sel[0].y, sel[0].h), (0.0, lh));
}

// spec: editor-view/selection-rendering
#[test]
fn multi_line_selection_covers_the_line_break() {
    let mut f = fonts();
    let mut e = editor("ab\ncd", options(), SIZE, 1.0, &mut f);
    set_selection(&mut e, (0, 1), (1, 1));
    let scene = paint(&mut e, &mut f);
    let (cl, sw, lh) = (
        e.layout().content_left,
        e.metrics().space_width,
        e.metrics().line_height,
    );
    let sel = fills(&scene, e.colors().selection);
    assert_eq!(sel.len(), 2);
    // line 0: from `b` past the end of the line (at least one device pixel)
    assert_eq!(sel[0].y, 0.0);
    assert!((sel[0].x - (cl + sw)).abs() < 0.01);
    assert!(sel[0].right() >= cl + 2.0 * sw + 1.0, "{}", sel[0].right());
    // line 1: only `c`
    assert_eq!(sel[1].y, lh);
    assert!((sel[1].x - cl).abs() < 0.01);
    assert!((sel[1].right() - (cl + sw)).abs() < 0.01);
}

// spec: editor-view/selection-rendering
#[test]
fn selected_empty_line_shows_a_stub() {
    let mut f = fonts();
    let mut e = editor("a\n\nb", options(), SIZE, 1.0, &mut f);
    set_selection(&mut e, (0, 0), (2, 0));
    let scene = paint(&mut e, &mut f);
    let sel = fills(&scene, e.colors().selection);
    assert_eq!(sel.len(), 2, "lines 0 and 1; line 2 has nothing selected");
    assert!(sel[1].w >= 1.0);
}

// spec: editor-view/selection-rendering
#[test]
fn inactive_selection_color() {
    let mut f = fonts();
    let mut e = editor("hello", options(), SIZE, 1.0, &mut f);
    set_selection(&mut e, (0, 1), (0, 4));
    e.set_focus(false);
    let scene = paint(&mut e, &mut f);
    assert!(fills(&scene, e.colors().selection).is_empty());
    assert_eq!(fills(&scene, e.colors().inactive_selection).len(), 1);
}

// --- current line highlight ---

// spec: editor-view/current-line-highlight
#[test]
fn background_highlight_in_dark_2026() {
    let mut f = fonts();
    let mut e = editor(&lines_text(5), options(), SIZE, 1.0, &mut f);
    set_cursor(&mut e, 2, 0);
    let scene = paint(&mut e, &mut f);
    let (cl, lh) = (e.layout().content_left, e.metrics().line_height);
    let fill = Color::hex(0x24_2526);
    assert_eq!(e.colors().line_highlight_background, Some(fill));
    let rows = fills(&scene, fill);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].x, rows[0].y, rows[0].w, rows[0].h),
        (cl, 2.0 * lh, e.layout().content_width, lh)
    );
    // no border at all: every border-only rectangle in the scene would show up here
    let any_border = scene.commands().iter().any(|i| {
        matches!(i, nuce_render::Item::Rect { border_width, fill, .. }
            if *border_width > 0.0 && fill.a == 0)
    });
    assert!(!any_border);
    // unfocused: the inactive color, which defaults to the focused one
    e.set_focus(false);
    let scene = paint(&mut e, &mut f);
    assert_eq!(fills(&scene, fill).len(), 1);
}

// spec: editor-view/current-line-highlight
#[test]
fn highlight_around_the_cursor_line() {
    let mut f = fonts();
    let mut e = common::editor_themed(&lines_text(5), options(), SIZE, 1.0, &mut f, "Dark Modern");
    set_cursor(&mut e, 2, 0);
    let scene = paint(&mut e, &mut f);
    let (cl, lh) = (e.layout().content_left, e.metrics().line_height);
    let border = Color::hex(0x28_2828);
    assert_eq!(e.colors().line_highlight_border, Some(border));
    assert_eq!(e.colors().line_highlight_background, None);
    let b = borders(&scene, border);
    assert_eq!(b.len(), 1);
    let (r, width) = b[0];
    assert_eq!(width, 2.0);
    assert_eq!((r.x, r.y, r.h), (cl, 2.0 * lh, lh));
    assert_eq!(r.w, e.layout().content_width);
}

// spec: editor-view/current-line-highlight
#[test]
fn high_contrast_border_is_one_pixel() {
    let mut f = fonts();
    let mut e = common::editor_themed(
        &lines_text(5),
        options(),
        SIZE,
        1.0,
        &mut f,
        "Dark High Contrast",
    );
    set_cursor(&mut e, 2, 0);
    let scene = paint(&mut e, &mut f);
    let border = e
        .colors()
        .line_highlight_border
        .expect("the high contrast theme has a line highlight border");
    let b = borders(&scene, border);
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].1, 1.0);
}

// spec: editor-view/current-line-highlight
#[test]
fn non_empty_selection_hides_the_highlight() {
    let mut f = fonts();
    for theme in ["Dark 2026", "Dark Modern"] {
        let mut e = common::editor_themed(&lines_text(5), options(), SIZE, 1.0, &mut f, theme);
        set_selection(&mut e, (2, 0), (2, 1));
        let scene = paint(&mut e, &mut f);
        let c = *e.colors();
        if let Some(b) = c.line_highlight_border {
            assert!(borders(&scene, b).is_empty(), "{theme}");
        }
        if let Some(bg) = c.line_highlight_background {
            assert!(fills(&scene, bg).is_empty(), "{theme}");
        }
    }
}

// spec: editor-view/current-line-highlight
#[test]
fn wrapped_cursor_line_is_filled_on_every_row() {
    let mut f = fonts();
    let o = EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..options()
    };
    let text = "aaaa bbbb cccc dddd\nsecond";
    let mut e = editor(text, o.clone(), SIZE, 1.0, &mut f);
    set_cursor(&mut e, 0, 0);
    let scene = paint(&mut e, &mut f);
    let lh = e.metrics().line_height;
    let rows = fills(&scene, Color::hex(0x24_2526));
    let ys: Vec<f64> = rows.iter().map(|r| r.y).collect();
    assert_eq!(ys, [0.0, lh], "both view lines of line 0, not line 1");
    // with a border-only theme only the cursor's own view line gets it
    let mut e = common::editor_themed(text, o, SIZE, 1.0, &mut f, "Dark Modern");
    set_cursor(&mut e, 0, 0);
    let scene = paint(&mut e, &mut f);
    let b = borders(&scene, Color::hex(0x28_2828));
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].0.y, 0.0);
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn a_plaintext_editor_queues_no_content_changes() {
    let mut f = fonts();
    let mut e = editor("hello", options(), SIZE, 1.0, &mut f);
    for _ in 0..5 {
        e.execute_type("x", &mut f, Instant::now());
        paint(&mut e, &mut f);
    }
    assert!(e.document_mut().take_content_changes().is_empty());
    // also when the language has no grammar
    e.set_language(&nuce_syntax::LanguageId::plaintext());
    for _ in 0..5 {
        e.execute_type("y", &mut f, Instant::now());
        paint(&mut e, &mut f);
    }
    assert!(e.document_mut().take_content_changes().is_empty());
}

// --- indent guides ---

fn guide_cells(scene: &Scene, e: &nuce_editor::Editor) -> Vec<(u32, u32, bool)> {
    let (cl, sw, lh) = (
        e.layout().content_left,
        e.metrics().space_width,
        e.metrics().line_height,
    );
    let c = e.colors();
    let mut out = Vec::new();
    for (color, active) in [(c.indent_guide, false), (c.indent_guide_active, true)] {
        for r in fills(scene, color) {
            assert_eq!(
                (r.w, r.h),
                (1.0, lh),
                "a guide is 1 px wide and a line tall"
            );
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            out.push((
                (r.y / lh).round() as u32,
                ((r.x - cl) / sw).round() as u32,
                active,
            ));
        }
    }
    out.sort_unstable();
    out
}

// spec: editor-view/indent-guides
#[test]
fn nested_guides() {
    let mut f = fonts();
    let mut e = editor("a\n    b\n        c\n    d", options(), SIZE, 1.0, &mut f);
    set_cursor(&mut e, 0, 0);
    let scene = paint(&mut e, &mut f);
    let cells: Vec<(u32, u32)> = guide_cells(&scene, &e)
        .into_iter()
        .map(|(l, c, _)| (l, c))
        .collect();
    assert_eq!(cells, vec![(1, 0), (2, 0), (2, 4), (3, 0)]);
}

// spec: editor-view/indent-guides
#[test]
fn blank_line_inside_a_block() {
    let mut f = fonts();
    let mut e = editor("a\n    b\n\n    c", options(), SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let cells = guide_cells(&scene, &e);
    assert!(cells.iter().any(|&(l, c, _)| (l, c) == (2, 0)), "{cells:?}");
    assert_eq!(cells.iter().filter(|c| c.0 == 2).count(), 1);
}

// spec: editor-view/indent-guides
#[test]
fn active_guide() {
    let mut f = fonts();
    let mut e = editor("a\n    b\n    c\nd", options(), SIZE, 1.0, &mut f);
    set_cursor(&mut e, 2, 0);
    let scene = paint(&mut e, &mut f);
    assert_eq!(
        guide_cells(&scene, &e),
        vec![(1, 0, true), (2, 0, true)],
        "the guides on lines 1 and 2 are active, and nothing else is drawn"
    );
}

// spec: editor-view/indent-guides
#[test]
fn guides_can_be_turned_off_and_the_active_highlight_too() {
    let mut f = fonts();
    let o = EditorOptions {
        guides_indentation: false,
        ..options()
    };
    let mut e = editor("a\n    b", o, SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    assert!(guide_cells(&scene, &e).is_empty());

    let o = EditorOptions {
        guides_highlight_active_indentation: false,
        ..options()
    };
    let mut e = editor("a\n    b\n    c\nd", o, SIZE, 1.0, &mut f);
    set_cursor(&mut e, 2, 0);
    let scene = paint(&mut e, &mut f);
    assert_eq!(guide_cells(&scene, &e), vec![(1, 0, false), (2, 0, false)]);
}

// --- scrollbars ---

fn slider_rects(scene: &Scene, _e: &nuce_editor::Editor, color: Color) -> Vec<common::R> {
    fills(scene, color)
}

// spec: editor-view/scrollbars
#[test]
fn slider_is_shown_only_while_the_pointer_is_over_the_editor_or_it_is_dragged() {
    let mut f = fonts();
    let mut e = editor(&lines_text(1000), options(), SIZE, 1.0, &mut f);
    let c = *e.colors();
    let scene = paint(&mut e, &mut f);
    assert!(
        slider_rects(&scene, &e, c.slider).is_empty(),
        "pointer away"
    );

    e.set_pointer_over(true);
    let scene = paint(&mut e, &mut f);
    let s = slider_rects(&scene, &e, c.slider);
    assert_eq!(s.len(), 1);
    // 14 px wide at the right edge; geometry from the scroll state
    let track = SIZE.1;
    let want = e.scroll().vertical_slider(track);
    assert_eq!((s[0].x, s[0].w), (SIZE.0 - 14.0, 14.0));
    assert_eq!((s[0].y, s[0].h), (0.0, want.length()));
    assert!(s[0].h >= 20.0);

    e.set_pointer_over(false);
    e.set_vertical_slider_state(SliderState::Active);
    let scene = paint(&mut e, &mut f);
    assert_eq!(
        slider_rects(&scene, &e, c.slider_active).len(),
        1,
        "dragged: drawn even with the pointer away"
    );
}

// spec: editor-view/scrollbars
#[test]
fn slider_colors_follow_hover_and_drag() {
    let mut f = fonts();
    let mut e = editor(&lines_text(1000), options(), SIZE, 1.0, &mut f);
    let c = *e.colors();
    e.set_pointer_over(true);
    e.set_vertical_slider_state(SliderState::Hover);
    let scene = paint(&mut e, &mut f);
    assert_eq!(slider_rects(&scene, &e, c.slider_hover).len(), 1);
    assert!(slider_rects(&scene, &e, c.slider).is_empty());
    e.set_vertical_slider_state(SliderState::Active);
    let scene = paint(&mut e, &mut f);
    assert_eq!(slider_rects(&scene, &e, c.slider_active).len(), 1);
    assert!(slider_rects(&scene, &e, c.slider_hover).is_empty());
}

// spec: editor-view/scrollbars
#[test]
fn horizontal_slider_when_wrapping_is_off() {
    let mut f = fonts();
    let long = "x".repeat(600);
    let mut e = editor(&long, options(), (400.0, 300.0), 1.0, &mut f);
    e.set_pointer_over(true);
    let scene = paint(&mut e, &mut f);
    let c = *e.colors();
    let h = slider_rects(&scene, &e, c.slider);
    assert_eq!(h.len(), 1, "only the horizontal slider overflows");
    assert_eq!((h[0].y, h[0].h), (300.0 - 12.0, 12.0));
    assert!(h[0].w >= 20.0 && h[0].x >= e.layout().content_left);

    // with wrapping on there is no horizontal scrollbar
    let o = EditorOptions {
        word_wrap: WordWrap::On,
        ..options()
    };
    let mut e = editor(&long, o, (400.0, 300.0), 1.0, &mut f);
    e.set_pointer_over(true);
    let scene = paint(&mut e, &mut f);
    assert!(
        fills(&scene, e.colors().slider)
            .iter()
            .all(|r| r.h != 12.0 || r.y != 288.0)
    );
}

// spec: editor-view/scrollbars
#[test]
fn no_overflow_no_scrollbar() {
    let mut f = fonts();
    let o = EditorOptions {
        scroll_beyond_last_line: false,
        ..options()
    };
    let mut e = editor("a\nb\nc", o, SIZE, 1.0, &mut f);
    e.set_pointer_over(true);
    let scene = paint(&mut e, &mut f);
    let c = *e.colors();
    for color in [c.slider, c.slider_hover, c.slider_active] {
        assert!(fills(&scene, color).is_empty());
    }
}

// --- Go to Line drawing ---

#[test]
fn go_to_line_box_text_and_range_highlight() {
    let mut f = fonts();
    let mut e = editor(&lines_text(30), options(), SIZE, 1.0, &mut f);
    let c = *e.colors();
    let plain = paint(&mut e, &mut f);
    assert!(fills(&plain, c.range_highlight).is_empty());
    {
        let g = e.goto_mut();
        g.open = true;
        g.text = "12".to_owned();
        g.preview = Some(Position::new(5, 0));
    }
    let scene = paint(&mut e, &mut f);
    let (cl, lh) = (e.layout().content_left, e.metrics().line_height);
    let hl = fills(&scene, c.range_highlight);
    assert_eq!(hl.len(), 1);
    assert_eq!((hl[0].x, hl[0].y, hl[0].h), (cl, 5.0 * lh, lh));
    assert!(texts(&scene).iter().any(|t| t.text == "12"
        && t.color == nuce_editor::colors::GotoBoxColors::from_theme(e.theme()).input_foreground));
    // the box is drawn after (over) everything else
    assert!(scene.commands().len() > plain.commands().len());
}

// spec: editor-view/indent-guides
#[test]
fn guides_on_a_huge_line_are_cheap_and_blink_frames_reuse_them() {
    let mut f = fonts();
    let text = format!("    {}", "x".repeat(8 * 1024 * 1024));
    let mut e = editor(&text, options(), SIZE, 1.0, &mut f);
    let t0 = Instant::now();
    for i in 0..50 {
        let scene = e.paint(&mut f, t0 + Duration::from_millis(500 * i)).scene;
        assert_eq!(guide_cells(&scene, &e).len(), 1);
    }
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn stop_rendering_cuts_on_a_grapheme_boundary() {
    let mut f = fonts();
    let o = EditorOptions {
        stop_rendering_line_after: 4,
        ..options()
    };
    // `e` + combining acute is two chars, one grapheme; the limit falls inside it
    let mut e = editor("abce\u{301}d", o, SIZE, 1.0, &mut f);
    let scene = paint(&mut e, &mut f);
    let fg = e.colors().foreground;
    let drawn = texts_in(&scene, fg, e.layout().content_left);
    assert_eq!(drawn[0].text, "abc");
}
