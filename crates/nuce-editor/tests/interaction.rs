//! Editor-level input tests: mouse, wheel, scrollbars, editing commands, reveal and Go to Line,
//! driven through `handle_event` / `execute` (headless; fonts only).

#![allow(
    clippy::float_cmp,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::format_collect
)]

mod common;

use common::{editor, fills, fonts, lines_text, options};
use nuce_editor::options::IS_MAC;
use nuce_editor::paint::scrollbar_tracks;
use nuce_editor::wrap::{WorkerMode, WrapTuning};
use nuce_editor::{ClipboardRequest, Editor, EditorOptions, Response, SliderState, WordWrap};
use nuce_platform::CursorIcon;
use nuce_platform::input::{
    InputEvent, Key, KeyEvent, Modifiers, MouseButton, NamedKey, WheelDelta,
};
use nuce_render::Fonts;
use nuce_text::{Document, Eol, Position, Selection};
use std::time::Instant;

const SIZE: (f64, f64) = (800.0, 400.0);

fn p(l: u32, c: u32) -> Position {
    Position::new(l, c)
}

#[allow(clippy::needless_pass_by_value)]
fn send(e: &mut Editor, f: &mut Fonts, ev: InputEvent) -> Response {
    e.handle_event(&ev, f, Instant::now())
}

fn exec(e: &mut Editor, f: &mut Fonts, id: &str) -> Response {
    e.execute(id, f, Instant::now())
}

#[allow(clippy::cast_possible_truncation)]
fn move_to(e: &mut Editor, f: &mut Fonts, x: f64, y: f64) -> Response {
    send(
        e,
        f,
        InputEvent::PointerMoved {
            x: x as f32,
            y: y as f32,
        },
    )
}

fn button(e: &mut Editor, f: &mut Fonts, pressed: bool, modifiers: Modifiers) -> Response {
    send(
        e,
        f,
        InputEvent::Button {
            button: MouseButton::Left,
            pressed,
            modifiers,
        },
    )
}

/// Logical pixel position of `col` characters into view line `line` (monospace font), vertically
/// centered in the line.
fn at(e: &Editor, line: u32, col: f64) -> (f64, f64) {
    let m = e.metrics();
    (
        e.layout().content_left + col * m.typical_halfwidth - e.scroll().left(),
        (f64::from(line) + 0.5) * m.line_height - e.scroll().top(),
    )
}

fn click(e: &mut Editor, f: &mut Fonts, x: f64, y: f64, mods: Modifiers) {
    move_to(e, f, x, y);
    button(e, f, true, mods);
    button(e, f, false, mods);
}

fn cursors(e: &Editor) -> Vec<Selection> {
    e.document().selections().as_slice().to_vec()
}

fn key(k: Key, text: Option<&str>) -> InputEvent {
    InputEvent::Key(KeyEvent {
        key: k,
        physical: String::new(),
        repeat: false,
        text: text.map(str::to_owned),
        modifiers: Modifiers::NONE,
    })
}

fn type_keys(e: &mut Editor, f: &mut Fonts, s: &str) {
    for c in s.chars() {
        let t = c.to_string();
        send(e, f, key(Key::Character(t.clone()), Some(&t)));
    }
}

fn named(e: &mut Editor, f: &mut Fonts, k: NamedKey) {
    send(e, f, key(Key::Named(k), None));
}

// --- Mouse interaction ---

// spec: editor-view/mouse-interaction
#[test]
fn click_places_the_cursor() {
    let mut f = fonts();
    let mut e = editor("abcdef\nabcdef\nabcdef", options(), SIZE, 1.0, &mut f);
    // right half of the third character of line 1: column 2.75
    let (x, y) = at(&e, 1, 2.75);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(cursors(&e), [Selection::cursor(p(1, 3))]);
    // left half goes to the boundary before it
    let (x, y) = at(&e, 1, 2.25);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(cursors(&e), [Selection::cursor(p(1, 2))]);
}

// spec: editor-view/mouse-interaction
#[test]
fn click_past_the_line_end_and_below_the_last_line() {
    let mut f = fonts();
    let mut e = editor("abc\nde\nfgh", options(), SIZE, 1.0, &mut f);
    let (x, y) = at(&e, 1, 30.0);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(cursors(&e), [Selection::cursor(p(1, 2))]);
    let (x, _) = at(&e, 0, 1.0);
    click(&mut e, &mut f, x, 300.0, Modifiers::NONE);
    assert_eq!(cursors(&e), [Selection::cursor(p(2, 3))]);
}

// spec: editor-view/mouse-interaction
#[test]
fn click_hits_grapheme_cluster_boundaries() {
    let mut f = fonts();
    let mut e = editor("e\u{301}x", options(), SIZE, 1.0, &mut f);
    for col in [0.1, 0.4, 0.6, 0.9, 1.4] {
        let (x, y) = at(&e, 0, col);
        click(&mut e, &mut f, x, y, Modifiers::NONE);
        let c = cursors(&e)[0].active;
        assert!(c == p(0, 0) || c == p(0, 3) || c == p(0, 4), "{col}: {c:?}");
    }
}

// spec: editor-view/mouse-interaction
#[test]
fn click_on_tab_expanded_text() {
    let mut f = fonts();
    let mut e = editor("a\tb", options(), SIZE, 1.0, &mut f);
    // the tab spans visible columns 1..4
    let (x, y) = at(&e, 0, 1.4);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(cursors(&e)[0].active, p(0, 1));
    let (x, y) = at(&e, 0, 3.6);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(cursors(&e)[0].active, p(0, 2));
}

// spec: editor-view/mouse-interaction
#[test]
fn click_on_wrapped_segments() {
    let mut f = fonts();
    let o = EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..options()
    };
    let mut e = editor("aaaa bbbb cccc dddd", o, SIZE, 1.0, &mut f);
    // view line 1 is "cccc dddd": column 2 of it
    let (x, y) = at(&e, 1, 2.0);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(cursors(&e)[0].active, p(0, 12));
    // past the end of the first view line: its end, shown on that line
    let (x, y) = at(&e, 0, 40.0);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(cursors(&e)[0].active, p(0, 10));
    let vp = e
        .cursors()
        .view_position(e.document(), e.view(), 0)
        .unwrap();
    assert_eq!(vp.line, 0);
}

// spec: editor-view/mouse-interaction
#[test]
fn drag_selects() {
    let mut f = fonts();
    let mut e = editor("abcdef\nabcdef\nabcdef", options(), SIZE, 1.0, &mut f);
    let (x, y) = at(&e, 0, 1.0);
    move_to(&mut e, &mut f, x, y);
    button(&mut e, &mut f, true, Modifiers::NONE);
    let (x, y) = at(&e, 2, 3.0);
    let r = move_to(&mut e, &mut f, x, y);
    assert!(r.redraw);
    button(&mut e, &mut f, false, Modifiers::NONE);
    assert_eq!(cursors(&e), [Selection::new(p(0, 1), p(2, 3))]);
    // moving without the button does not change the selection
    let (x, y) = at(&e, 0, 5.0);
    move_to(&mut e, &mut f, x, y);
    assert_eq!(cursors(&e), [Selection::new(p(0, 1), p(2, 3))]);
}

// spec: editor-view/mouse-interaction
#[test]
fn shift_click_extends_the_primary_and_removes_other_cursors() {
    let mut f = fonts();
    let mut e = editor("abcdef\nabcdef\nabcdef", options(), SIZE, 1.0, &mut f);
    e.document_mut().set_selections(
        &[
            Selection::new(p(0, 1), p(0, 2)),
            Selection::new(p(1, 1), p(1, 3)),
            Selection::cursor(p(2, 0)),
        ],
        1,
    );
    let (x, y) = at(&e, 2, 5.0);
    click(&mut e, &mut f, x, y, Modifiers::SHIFT);
    assert_eq!(cursors(&e), [Selection::new(p(1, 1), p(2, 5))]);
}

// spec: editor-view/mouse-interaction
#[test]
fn alt_click_adds_a_cursor() {
    let mut f = fonts();
    let mut e = editor(&lines_text(6), options(), SIZE, 1.0, &mut f);
    let (x, y) = at(&e, 3, 2.0);
    click(&mut e, &mut f, x, y, Modifiers::ALT);
    let sel = cursors(&e);
    assert_eq!(
        sel,
        [Selection::cursor(p(0, 0)), Selection::cursor(p(3, 2))]
    );
    assert_eq!(
        e.document().selections().primary(),
        Selection::cursor(p(3, 2))
    );
}

// spec: editor-view/mouse-interaction
#[test]
fn alt_press_and_drag_extends_the_new_cursor() {
    let mut f = fonts();
    let mut e = editor(&lines_text(6), options(), SIZE, 1.0, &mut f);
    let (x, y) = at(&e, 3, 1.0);
    move_to(&mut e, &mut f, x, y);
    button(&mut e, &mut f, true, Modifiers::ALT);
    let (x, y) = at(&e, 3, 4.0);
    move_to(&mut e, &mut f, x, y);
    button(&mut e, &mut f, false, Modifiers::ALT);
    assert_eq!(
        cursors(&e),
        [Selection::cursor(p(0, 0)), Selection::new(p(3, 1), p(3, 4))]
    );
}

// spec: editor-view/mouse-interaction
#[test]
fn line_number_click_selects_the_line() {
    let mut f = fonts();
    let mut e = editor("a\nbc\nd", options(), SIZE, 1.0, &mut f);
    let lh = e.metrics().line_height;
    let x = e.layout().line_numbers_left + e.layout().line_numbers_width - 3.0;
    click(&mut e, &mut f, x, 1.5 * lh, Modifiers::NONE);
    assert_eq!(cursors(&e), [Selection::new(p(1, 0), p(2, 0))]);
    // the last line has no line break to include
    click(&mut e, &mut f, x, 2.5 * lh, Modifiers::NONE);
    assert_eq!(cursors(&e), [Selection::new(p(2, 0), p(2, 1))]);
}

// spec: editor-view/mouse-interaction
#[test]
fn pointer_icon_is_text_over_the_text_area() {
    let mut f = fonts();
    let mut e = editor(&lines_text(5), options(), SIZE, 1.0, &mut f);
    let (x, y) = at(&e, 1, 3.0);
    assert_eq!(move_to(&mut e, &mut f, x, y).cursor_icon, CursorIcon::Text);
    let gutter_x = e.layout().line_numbers_left + 5.0;
    assert_eq!(
        move_to(&mut e, &mut f, gutter_x, y).cursor_icon,
        CursorIcon::Default
    );
    let r = send(&mut e, &mut f, InputEvent::PointerLeft);
    assert_eq!(r.cursor_icon, CursorIcon::Default);
}

// spec: editor-view/mouse-interaction
#[test]
fn a_click_on_a_partly_visible_line_reveals_it_and_scrolls_no_further() {
    let mut f = fonts();
    let mut e = editor(&lines_text(100), options(), (800.0, 400.0), 1.0, &mut f);
    let lh = e.metrics().line_height;
    // 400 / 19 = 21.05: line 21 shows one pixel row at the bottom
    let y = 399.5;
    let (x, _) = at(&e, 0, 1.0);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(cursors(&e)[0].active.line, 21);
    assert_eq!(e.scroll().top(), 22.0 * lh - 400.0);
    // a fully visible line does not scroll
    let top = e.scroll().top();
    let (x, y) = at(&e, 10, 1.0);
    click(&mut e, &mut f, x, y, Modifiers::NONE);
    assert_eq!(e.scroll().top(), top);
}

// --- Scrolling and scrollbars ---

// spec: editor-view/scrolling
#[test]
fn wheel_events_scroll_with_alt_and_shift() {
    let mut f = fonts();
    let mut e = editor(&lines_text(1000), options(), SIZE, 1.0, &mut f);
    let notch = |m| InputEvent::Wheel {
        delta: WheelDelta::Lines { x: 0.0, y: 1.0 },
        modifiers: m,
    };
    let r = send(&mut e, &mut f, notch(Modifiers::NONE));
    assert!(r.redraw);
    assert_eq!(e.scroll().top(), 50.0);
    send(&mut e, &mut f, notch(Modifiers::ALT));
    assert_eq!(e.scroll().top(), 300.0);
    let px = InputEvent::Wheel {
        delta: WheelDelta::Pixels { x: 0.0, y: -30.0 },
        modifiers: Modifiers::NONE,
    };
    send(&mut e, &mut f, px);
    assert_eq!(e.scroll().top(), 270.0);
    assert_eq!(cursors(&e), [Selection::cursor(p(0, 0))]);
}

// spec: editor-view/scrolling
#[test]
fn shift_wheel_scrolls_horizontally_except_on_macos() {
    let mut f = fonts();
    let long = "x".repeat(400);
    let mut e = editor(&long, options(), SIZE, 1.0, &mut f);
    let notch = InputEvent::Wheel {
        delta: WheelDelta::Lines { x: 0.0, y: 1.0 },
        modifiers: Modifiers::SHIFT,
    };
    send(&mut e, &mut f, notch);
    if IS_MAC {
        assert_eq!(e.scroll().left(), 0.0);
    } else {
        assert_eq!(e.scroll().left(), 50.0);
        assert_eq!(e.scroll().top(), 0.0);
    }
}

fn scrolling_editor(f: &mut Fonts) -> Editor {
    editor(&lines_text(100), options(), SIZE, 1.0, f)
}

// spec: editor-view/scrollbars
#[test]
fn slider_drag_scrolls_proportionally() {
    let mut f = fonts();
    let mut e = scrolling_editor(&mut f);
    let (v_track, _) = scrollbar_tracks(e.scroll(), e.layout());
    let s = e.scroll().vertical_slider(v_track);
    let sx = e.layout().width - 7.0;
    move_to(&mut e, &mut f, sx, s.length() / 2.0);
    assert_eq!(e.pointer_ui().vertical_slider, SliderState::Hover);
    button(&mut e, &mut f, true, Modifiers::NONE);
    assert_eq!(e.pointer_ui().vertical_slider, SliderState::Active);
    let travel = v_track - s.length();
    move_to(&mut e, &mut f, sx, s.length() / 2.0 + travel / 2.0);
    let range = e.scroll().scroll_height() - e.layout().height;
    assert!(
        (e.scroll().top() - range / 2.0).abs() <= 1.0,
        "{}",
        e.scroll().top()
    );
    // the slider is drawn in the active color while dragged
    let scene = e.paint(&mut f, Instant::now()).scene;
    assert_eq!(fills(&scene, e.colors().slider_active).len(), 1);
    button(&mut e, &mut f, false, Modifiers::NONE);
    assert_eq!(e.pointer_ui().vertical_slider, SliderState::Hover);
    // a cursor was not placed by the drag
    assert_eq!(cursors(&e), [Selection::cursor(p(0, 0))]);
}

// spec: editor-view/scrollbars
#[test]
fn track_press_centers_the_slider() {
    let mut f = fonts();
    let mut e = scrolling_editor(&mut f);
    let (v_track, _) = scrollbar_tracks(e.scroll(), e.layout());
    let sx = e.layout().width - 7.0;
    let y = v_track * 0.75;
    move_to(&mut e, &mut f, sx, y);
    button(&mut e, &mut f, true, Modifiers::NONE);
    let s = e.scroll().vertical_slider(v_track);
    let center = s.position(e.scroll().top()) + s.length() / 2.0;
    assert!((center - y).abs() <= 1.0, "{center} vs {y}");
    button(&mut e, &mut f, false, Modifiers::NONE);
}

// spec: editor-view/scrollbars
#[test]
fn sliders_show_only_while_the_pointer_is_over_the_editor() {
    let mut f = fonts();
    let mut e = scrolling_editor(&mut f);
    let normal = e.colors().slider;
    let hover = e.colors().slider_hover;
    let (x, y) = at(&e, 3, 3.0);
    assert!(fills(&e.paint(&mut f, Instant::now()).scene, normal).is_empty());
    move_to(&mut e, &mut f, x, y);
    assert!(e.pointer_ui().over_editor);
    assert_eq!(
        fills(&e.paint(&mut f, Instant::now()).scene, normal).len(),
        1
    );
    // over the slider: the hover color
    let sx = e.layout().width - 7.0;
    move_to(&mut e, &mut f, sx, 5.0);
    assert_eq!(
        fills(&e.paint(&mut f, Instant::now()).scene, hover).len(),
        1
    );
    let r = send(&mut e, &mut f, InputEvent::PointerLeft);
    assert!(r.redraw);
    assert!(!e.pointer_ui().over_editor);
    let scene = e.paint(&mut f, Instant::now()).scene;
    assert!(fills(&scene, normal).is_empty() && fills(&scene, hover).is_empty());
}

// spec: editor-view/scrollbars
#[test]
fn horizontal_slider_drag() {
    let mut f = fonts();
    let long = "x".repeat(600);
    let mut e = editor(&long, options(), SIZE, 1.0, &mut f);
    let (_, h_track) = scrollbar_tracks(e.scroll(), e.layout());
    let s = e.scroll().horizontal_slider(h_track);
    assert!(s.visible());
    let sy = e.layout().height - 6.0;
    let sx = e.layout().content_left + s.length() / 2.0;
    move_to(&mut e, &mut f, sx, sy);
    assert_eq!(e.pointer_ui().horizontal_slider, SliderState::Hover);
    button(&mut e, &mut f, true, Modifiers::NONE);
    move_to(&mut e, &mut f, sx + (h_track - s.length()), sy);
    button(&mut e, &mut f, false, Modifiers::NONE);
    let range = e.scroll().scroll_width() - e.layout().content_width;
    assert!((e.scroll().left() - range).abs() <= 1.0);
}

// --- Focus ---

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn focus_events_set_the_focus() {
    let mut f = fonts();
    let mut e = editor("a", options(), SIZE, 1.0, &mut f);
    send(&mut e, &mut f, InputEvent::Focus(false));
    assert!(!e.is_focused());
    send(&mut e, &mut f, InputEvent::Focus(true));
    assert!(e.is_focused());
}

// --- Editing commands ---

// spec: editor-view/editing-commands
#[test]
fn whole_line_copy_and_paste_round_trip() {
    let mut f = fonts();
    let mut e = editor("ab\ncd", options(), SIZE, 1.0, &mut f);
    let r = exec(&mut e, &mut f, "editor.action.clipboardCopyAction");
    assert_eq!(
        r.clipboard,
        Some(ClipboardRequest::Write {
            text: "ab\n".into()
        })
    );
    e.document_mut()
        .set_selections(&[Selection::cursor(p(1, 1))], 0);
    let r = exec(&mut e, &mut f, "editor.action.clipboardPasteAction");
    assert_eq!(r.clipboard, Some(ClipboardRequest::Read));
    assert_eq!(e.document().text(), "ab\ncd");
    e.paste_text(Some("ab\n".into()), &mut f, Instant::now());
    assert_eq!(e.document().text(), "ab\nab\ncd");
}

// spec: editor-view/editing-commands
#[test]
fn foreign_clipboard_text_drops_the_metadata() {
    let mut f = fonts();
    let mut e = editor("xy", options(), SIZE, 1.0, &mut f);
    exec(&mut e, &mut f, "editor.action.clipboardCopyAction");
    e.document_mut()
        .set_selections(&[Selection::cursor(p(0, 1))], 0);
    exec(&mut e, &mut f, "editor.action.clipboardPasteAction");
    e.paste_text(Some("zz".into()), &mut f, Instant::now());
    assert_eq!(e.document().text(), "xzzy");
}

// spec: editor-view/editing-commands
#[test]
fn cut_writes_the_text_and_pastes_back_with_metadata() {
    let mut f = fonts();
    let mut e = editor("ab\ncd", options(), SIZE, 1.0, &mut f);
    let r = exec(&mut e, &mut f, "editor.action.clipboardCutAction");
    assert_eq!(
        r.clipboard,
        Some(ClipboardRequest::Write {
            text: "ab\n".into()
        })
    );
    assert_eq!(e.document().text(), "cd");
    e.document_mut()
        .set_selections(&[Selection::cursor(p(0, 1))], 0);
    e.paste_text(Some("ab\n".into()), &mut f, Instant::now());
    assert_eq!(e.document().text(), "ab\ncd");
    // no clipboard text: nothing happens
    let r = e.paste_text(None, &mut f, Instant::now());
    assert!(!r.redraw);
}

// spec: editor-view/editing-commands
#[test]
fn type_delete_undo_redo() {
    let mut f = fonts();
    let mut e = editor("ab", options(), SIZE, 1.0, &mut f);
    e.document_mut()
        .set_selections(&[Selection::cursor(p(0, 1))], 0);
    e.execute_type("xyz", &mut f, Instant::now());
    assert_eq!(e.document().text(), "axyzb");
    e.execute_type("\n", &mut f, Instant::now());
    assert_eq!(e.document().text(), "axyz\nb");
    exec(&mut e, &mut f, "deleteLeft");
    assert_eq!(e.document().text(), "axyzb");
    exec(&mut e, &mut f, "deleteRight");
    assert_eq!(e.document().text(), "axyz");
    exec(&mut e, &mut f, "undo");
    assert_eq!(e.document().text(), "axyzb");
    exec(&mut e, &mut f, "redo");
    assert_eq!(e.document().text(), "axyz");
    assert!(!exec(&mut e, &mut f, "no.such.command").handled);
}

// spec: editor-view/editing-commands
#[test]
fn typing_reveals_the_cursor() {
    let mut f = fonts();
    let mut e = editor(&lines_text(100), options(), SIZE, 1.0, &mut f);
    let lh = e.metrics().line_height;
    e.document_mut()
        .set_selections(&[Selection::cursor(p(80, 0))], 0);
    assert_eq!(e.scroll().top(), 0.0);
    e.execute_type("x", &mut f, Instant::now());
    let top = e.scroll().top();
    assert!(top <= 80.0 * lh && 81.0 * lh <= top + 400.0, "{top}");
    assert_eq!(top, 81.0 * lh - 400.0);
}

// spec: editor-view/editing-commands
#[test]
fn typing_restarts_the_blink() {
    let mut f = fonts();
    let mut e = editor("a", options(), SIZE, 1.0, &mut f);
    let t0 = Instant::now();
    e.tick(t0);
    let later = t0 + std::time::Duration::from_millis(600);
    e.tick(later);
    assert!(!e.cursor_visible(later));
    e.execute_type("b", &mut f, later);
    assert!(e.cursor_visible(later));
    assert!(e.cursor_visible(later + std::time::Duration::from_millis(499)));
}

fn assert_wrap_in_sync(e: &Editor, o: &EditorOptions, what: &str) {
    use nuce_editor::ViewModel;
    let text = e.document().text();
    let mut fresh = Editor::new(Document::from_text(&text, Eol::Lf), o.clone());
    fresh.set_size(SIZE.0, SIZE.1, 1.0);
    let (a, b) = (e.document().buffer(), fresh.document().buffer());
    let (va, vb) = (e.view(), fresh.view());
    assert_eq!(
        va.view_line_count(a),
        vb.view_line_count(b),
        "{what}: view line count"
    );
    for v in 0..vb.view_line_count(b) {
        assert_eq!(
            va.view_line_span(a, v),
            vb.view_line_span(b, v),
            "{what}: {v}"
        );
    }
}

// spec: editor-view/editing-commands
#[test]
fn every_text_change_keeps_the_wrap_in_sync() {
    let mut f = fonts();
    let o = EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..options()
    };
    let text: String = (0..40)
        .map(|i| format!("line {i} aaaa bbbb cccc dddd eeee\n"))
        .collect();
    let mut e = editor(&text, o.clone(), SIZE, 1.0, &mut f);
    let set = |e: &mut Editor, s: &[Selection]| e.document_mut().set_selections(s, 0);
    set(&mut e, &[Selection::cursor(p(3, 9))]);
    e.execute_type("\n", &mut f, Instant::now());
    assert_wrap_in_sync(&e, &o, "enter");
    e.execute_type("zz zz zz zz zz zz", &mut f, Instant::now());
    assert_wrap_in_sync(&e, &o, "type");
    exec(&mut e, &mut f, "undo");
    assert_wrap_in_sync(&e, &o, "undo typing");
    exec(&mut e, &mut f, "undo");
    assert_wrap_in_sync(&e, &o, "undo enter");
    exec(&mut e, &mut f, "redo");
    assert_wrap_in_sync(&e, &o, "redo");
    // multi-cursor, far apart and on the same line
    set(
        &mut e,
        &[
            Selection::cursor(p(1, 4)),
            Selection::cursor(p(1, 8)),
            Selection::cursor(p(20, 0)),
        ],
    );
    e.execute_type("\n", &mut f, Instant::now());
    assert_wrap_in_sync(&e, &o, "multi enter");
    exec(&mut e, &mut f, "undo");
    assert_wrap_in_sync(&e, &o, "multi undo");
    // cut a few lines, paste them elsewhere
    set(&mut e, &[Selection::new(p(5, 3), p(9, 2))]);
    exec(&mut e, &mut f, "editor.action.clipboardCutAction");
    assert_wrap_in_sync(&e, &o, "cut");
    set(&mut e, &[Selection::cursor(p(15, 6))]);
    let clip = "paste one aaa bbb ccc\nsecond ddd eee fff ggg\nthird";
    e.paste_text(Some(clip.into()), &mut f, Instant::now());
    assert_wrap_in_sync(&e, &o, "paste");
    exec(&mut e, &mut f, "undo");
    assert_wrap_in_sync(&e, &o, "undo paste");
    exec(&mut e, &mut f, "undo");
    assert_wrap_in_sync(&e, &o, "undo cut");
    set(&mut e, &[Selection::new(p(2, 0), p(30, 4))]);
    exec(&mut e, &mut f, "deleteLeft");
    assert_wrap_in_sync(&e, &o, "delete range");
}

// spec: editor-view/editing-commands
#[test]
fn a_large_paste_is_wrapped_around_the_cursor_before_it_is_revealed() {
    let mut f = fonts();
    let o = EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..options()
    };
    let text: String = (0..30_000).map(|_| "aaaa bbbb cccc dddd eeee\n").collect();
    let mut e = Editor::with_tuning(
        Document::from_text(&text, Eol::Lf),
        o,
        std::sync::Arc::new(|| {}),
        WrapTuning {
            worker: WorkerMode::Manual,
            ..WrapTuning::default()
        },
    );
    e.set_size(SIZE.0, SIZE.1, 1.0);
    e.set_focus(true);
    let _ = e.paint(&mut f, Instant::now());
    let last = e.document().buffer().line_count() - 1;
    e.document_mut()
        .set_selections(&[Selection::cursor(p(last, 0))], 0);
    let clip = vec!["ffff gggg hhhh iiii jjjj"; 4_000].join("\n");
    e.paste_text(Some(clip), &mut f, Instant::now());
    let vp = e
        .cursors()
        .view_position(e.document(), e.view(), 0)
        .unwrap();
    // the cursor's view line is a wrapped segment, not a one-line placeholder
    {
        use nuce_editor::ViewModel;
        let text = e.view().view_line(e.document().buffer(), vp.line);
        assert!(text.len() <= 10, "placeholder line: {text:?}");
    }
    let lh = e.metrics().line_height;
    let y = f64::from(vp.line) * lh;
    assert!(
        y >= e.scroll().top() && y + lh <= e.scroll().top() + SIZE.1,
        "cursor line {} not visible at top {}",
        vp.line,
        e.scroll().top()
    );
}

// --- Revealing the primary cursor ---

// spec: editor-view/revealing-the-primary-cursor
#[test]
fn moving_down_past_the_bottom_reveals_the_cursor() {
    let mut f = fonts();
    // height 760 = 40 lines of 19
    let mut e = editor(&lines_text(100), options(), (800.0, 760.0), 1.0, &mut f);
    let lh = e.metrics().line_height;
    e.document_mut()
        .set_selections(&[Selection::cursor(p(39, 0))], 0);
    exec(&mut e, &mut f, "cursorDown");
    assert_eq!(e.document().selections().primary().active.line, 40);
    assert_eq!(e.scroll().top(), 41.0 * lh - 760.0);
}

// spec: editor-view/revealing-the-primary-cursor
#[test]
fn a_visible_cursor_does_not_scroll() {
    let mut f = fonts();
    let mut e = editor(&lines_text(100), options(), SIZE, 1.0, &mut f);
    e.scroll_mut().set_top(95.0);
    let top = e.scroll().top();
    e.document_mut()
        .set_selections(&[Selection::cursor(p(10, 0))], 0);
    exec(&mut e, &mut f, "cursorDown");
    assert_eq!(e.scroll().top(), top);
    // above the viewport: becomes the top line
    e.document_mut()
        .set_selections(&[Selection::cursor(p(1, 0))], 0);
    exec(&mut e, &mut f, "cursorUp");
    assert_eq!(e.scroll().top(), 0.0);
}

// spec: editor-view/revealing-the-primary-cursor
#[test]
fn insert_cursor_below_reveals_the_added_cursor_not_the_primary() {
    let mut f = fonts();
    let mut e = editor(&lines_text(100), options(), SIZE, 1.0, &mut f);
    let lh = e.metrics().line_height;
    for _ in 0..40 {
        exec(&mut e, &mut f, "editor.action.insertCursorBelow");
    }
    // the primary stays on line 0, but the view follows the bottommost cursor
    assert_eq!(e.document().selections().primary().active.line, 0);
    let last = e
        .document()
        .selections()
        .as_slice()
        .last()
        .unwrap()
        .active
        .line;
    assert_eq!(last, 40);
    assert_eq!(e.scroll().top(), 41.0 * lh - 400.0);
    // and Above reveals the topmost
    for _ in 0..3 {
        exec(&mut e, &mut f, "editor.action.insertCursorAbove");
    }
    // line 0 is the topmost already: it is revealed
    assert_eq!(e.scroll().top(), 0.0);
}

// spec: editor-view/revealing-the-primary-cursor
#[test]
fn horizontal_reveal_follows_the_cursor() {
    let mut f = fonts();
    let long = "x".repeat(400);
    let mut e = editor(&long, options(), SIZE, 1.0, &mut f);
    exec(&mut e, &mut f, "cursorEnd");
    assert!(e.scroll().left() > 0.0);
    exec(&mut e, &mut f, "cursorHome");
    assert_eq!(e.scroll().left(), 0.0);
}

// --- Scroll commands, word wrap toggle ---

// spec: editor-view/scrolling
#[test]
fn scroll_line_commands_move_one_line_without_moving_cursors() {
    let mut f = fonts();
    let mut e = editor(&lines_text(100), options(), SIZE, 1.0, &mut f);
    let lh = e.metrics().line_height;
    exec(&mut e, &mut f, "scrollLineDown");
    exec(&mut e, &mut f, "scrollLineDown");
    exec(&mut e, &mut f, "scrollLineUp");
    assert_eq!(e.scroll().top(), lh);
    assert_eq!(cursors(&e), [Selection::cursor(p(0, 0))]);
}

// spec: editor-view/word-wrap
#[test]
fn toggle_word_wrap_command() {
    let mut f = fonts();
    let mut e = editor(&"word ".repeat(200), options(), SIZE, 1.0, &mut f);
    assert_eq!(e.options().word_wrap, WordWrap::Off);
    exec(&mut e, &mut f, "editor.action.toggleWordWrap");
    assert_eq!(e.options().word_wrap, WordWrap::On);
    assert!(e.scroll().view_line_count() > 1);
    exec(&mut e, &mut f, "editor.action.toggleWordWrap");
    assert_eq!(e.options().word_wrap, WordWrap::Off);
    assert_eq!(e.scroll().view_line_count(), 1);
}

// --- Go to Line ---

fn goto_scene_setup(f: &mut Fonts) -> Editor {
    editor(&lines_text(5000), options(), (800.0, 400.0), 1.0, f)
}

// spec: editor-view/go-to-line
#[test]
fn preview_and_cancel() {
    let mut f = fonts();
    let mut e = goto_scene_setup(&mut f);
    let lh = e.metrics().line_height;
    e.document_mut()
        .set_selections(&[Selection::new(p(2, 1), p(3, 2))], 0);
    let before = cursors(&e);
    assert_eq!(e.scroll().top(), 0.0);
    exec(&mut e, &mut f, "workbench.action.gotoLine");
    assert!(e.is_goto_open());
    type_keys(&mut e, &mut f, "2500");
    assert_eq!(e.goto().text, "2500");
    assert_eq!(e.goto().preview, Some(p(2499, 0)));
    // line 2499 is shown near the vertical center
    let center = 2499.0 * lh + lh / 2.0 - e.scroll().top();
    assert!((center - 200.0).abs() <= lh, "center at {center}");
    // the range highlight is drawn
    let scene = e.paint(&mut f, Instant::now()).scene;
    assert_eq!(fills(&scene, e.colors().range_highlight).len(), 1);
    // selections are unchanged while previewing
    assert_eq!(cursors(&e), before);
    named(&mut e, &mut f, NamedKey::Escape);
    assert!(!e.is_goto_open());
    assert_eq!(e.scroll().top(), 0.0);
    assert_eq!(cursors(&e), before);
    let scene = e.paint(&mut f, Instant::now()).scene;
    assert!(fills(&scene, e.colors().range_highlight).is_empty());
}

// spec: editor-view/go-to-line
#[test]
fn preview_centers_even_when_the_line_is_visible() {
    let mut f = fonts();
    let mut e = goto_scene_setup(&mut f);
    let lh = e.metrics().line_height;
    e.scroll_mut().set_top(100.0 * lh);
    exec(&mut e, &mut f, "workbench.action.gotoLine");
    // line 111 is visible (near the top) already
    type_keys(&mut e, &mut f, "111");
    let center = 110.0 * lh + lh / 2.0 - e.scroll().top();
    assert!((center - 200.0).abs() <= lh, "center at {center}");
}

// spec: editor-view/go-to-line
#[test]
fn enter_places_the_cursor_and_keeps_the_view() {
    let mut f = fonts();
    let mut e = editor("a\nb\nabcdefgh\nd", options(), SIZE, 1.0, &mut f);
    exec(&mut e, &mut f, "workbench.action.gotoLine");
    type_keys(&mut e, &mut f, "3:5");
    named(&mut e, &mut f, NamedKey::Enter);
    assert!(!e.is_goto_open());
    assert_eq!(cursors(&e), [Selection::cursor(p(2, 4))]);

    // Backspace edits the input; the other separators and negatives work end to end
    let mut e = editor(&lines_text(10), options(), SIZE, 1.0, &mut f);
    exec(&mut e, &mut f, "workbench.action.gotoLine");
    type_keys(&mut e, &mut f, "-12");
    named(&mut e, &mut f, NamedKey::Backspace);
    assert_eq!(e.goto().text, "-1");
    named(&mut e, &mut f, NamedKey::Enter);
    // (the last line is the empty line after the final line break)
    assert_eq!(cursors(&e), [Selection::cursor(p(10, 0))]);

    // the view stays where the preview put it
    let mut e = goto_scene_setup(&mut f);
    exec(&mut e, &mut f, "workbench.action.gotoLine");
    type_keys(&mut e, &mut f, "2500");
    let top = e.scroll().top();
    named(&mut e, &mut f, NamedKey::Enter);
    assert_eq!(e.scroll().top(), top);
    assert_eq!(cursors(&e), [Selection::cursor(p(2499, 0))]);
}

// spec: editor-view/go-to-line
#[test]
fn the_box_takes_only_text_backspace_enter_and_escape() {
    let mut f = fonts();
    let mut e = editor(&lines_text(10), options(), SIZE, 1.0, &mut f);
    // closed: keys are not handled by the editor
    let r = send(&mut e, &mut f, key(Key::Character("a".into()), Some("a")));
    assert!(!r.handled);
    exec(&mut e, &mut f, "workbench.action.gotoLine");
    let r = send(&mut e, &mut f, key(Key::Named(NamedKey::ArrowDown), None));
    assert!(r.handled && !r.redraw);
    let ctrl = InputEvent::Key(KeyEvent {
        key: Key::Character("a".into()),
        physical: String::new(),
        repeat: false,
        text: Some("\u{1}".into()),
        modifiers: Modifiers::CTRL,
    });
    send(&mut e, &mut f, ctrl);
    assert_eq!(e.goto().text, "");
    assert_eq!(cursors(&e), [Selection::cursor(p(0, 0))]);
    // an unparsable text previews nothing
    type_keys(&mut e, &mut f, "zz");
    assert_eq!(e.goto().preview, None);
    named(&mut e, &mut f, NamedKey::Escape);
    assert!(!e.is_goto_open());
}

// spec: editor-view/go-to-line
#[test]
fn enter_without_a_position_keeps_the_box_open() {
    let mut f = fonts();
    let mut e = editor(&lines_text(10), options(), SIZE, 1.0, &mut f);
    let before = cursors(&e);
    exec(&mut e, &mut f, "workbench.action.gotoLine");
    named(&mut e, &mut f, NamedKey::Enter);
    assert!(e.is_goto_open());
    type_keys(&mut e, &mut f, "zz");
    named(&mut e, &mut f, NamedKey::Enter);
    assert!(e.is_goto_open());
    assert_eq!(cursors(&e), before);
}

// spec: editor-view/mouse-interaction
#[test]
fn dragging_past_a_wrapped_segment_end_shows_the_cursor_at_that_end() {
    let mut f = fonts();
    let o = EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..options()
    };
    let mut e = editor("aaaa bbbb cccc dddd", o, SIZE, 1.0, &mut f);
    let (x, y) = at(&e, 1, 2.0);
    move_to(&mut e, &mut f, x, y);
    button(&mut e, &mut f, true, Modifiers::NONE);
    let (x, y) = at(&e, 0, 40.0);
    move_to(&mut e, &mut f, x, y);
    button(&mut e, &mut f, false, Modifiers::NONE);
    assert_eq!(cursors(&e), [Selection::new(p(0, 12), p(0, 10))]);
    let vp = e
        .cursors()
        .view_position(e.document(), e.view(), 0)
        .unwrap();
    assert_eq!(vp.line, 0);
}

// spec: editor-view/mouse-interaction
#[test]
fn dragging_to_the_same_offset_redraws_only_when_the_affinity_changes() {
    let mut f = fonts();
    let o = EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 10,
        ..options()
    };
    let mut e = editor("aaaa bbbb cccc dddd", o, SIZE, 1.0, &mut f);
    let (x, y) = at(&e, 1, 0.0);
    move_to(&mut e, &mut f, x, y);
    button(&mut e, &mut f, true, Modifiers::NONE);
    let (x, y) = at(&e, 0, 40.0);
    let r = move_to(&mut e, &mut f, x, y);
    assert!(r.redraw);
    assert_eq!(cursors(&e), [Selection::cursor(p(0, 10))]);
    let vp = e
        .cursors()
        .view_position(e.document(), e.view(), 0)
        .unwrap();
    assert_eq!(vp.line, 0);
    let r = move_to(&mut e, &mut f, x, y);
    assert!(!r.redraw);
}

// spec: editor-view/mouse-interaction
#[test]
fn releasing_the_button_redraws_only_when_the_slider_state_changed() {
    let mut f = fonts();
    let mut e = editor(&lines_text(100), options(), SIZE, 1.0, &mut f);
    let (x, y) = at(&e, 2, 2.0);
    move_to(&mut e, &mut f, x, y);
    button(&mut e, &mut f, true, Modifiers::NONE);
    assert!(!button(&mut e, &mut f, false, Modifiers::NONE).redraw);
    let sx = e.layout().width - 7.0;
    move_to(&mut e, &mut f, sx, 5.0);
    button(&mut e, &mut f, true, Modifiers::NONE);
    assert!(button(&mut e, &mut f, false, Modifiers::NONE).redraw);
}
