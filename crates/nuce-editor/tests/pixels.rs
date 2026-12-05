//! Offscreen pixel tests (need a GPU adapter; skipped without one, a failure when `CI` is set)
//! and the golden image.
//!
//! The goldens live in `tests/golden/` (`editor_default.png`, `editor_rust_highlighted.png`). Regenerate it with
//! `NUCE_UPDATE_GOLDENS=1 cargo test -p nuce-editor --test pixels` and inspect the PNG. It is
//! rendered on a software adapter (Mesa lavapipe) with only the bundled Droid Sans Mono, and
//! compared with +-2 per channel and at most 0.1% of pixels beyond that. It is only compared on
//! Linux.

#![allow(
    clippy::float_cmp,
    clippy::many_single_char_names,
    clippy::cast_precision_loss,
    clippy::format_collect,
    clippy::similar_names
)]

mod common;

use common::{editor, options, rgba};
use nuce_editor::Editor;
use nuce_render::{Image, Renderer};
use nuce_text::{Position, Selection};
use std::time::Instant;

const TOLERANCE: u8 = 2;
const MAX_BAD_FRACTION: f64 = 0.001;

/// Paints `e` with the renderer's own fonts and renders it at `scale`.
fn render(r: &mut Renderer, e: &mut Editor, size: (u32, u32), scale: f64) -> Image {
    // The cursor is in its visible phase, however long the test took so far.
    e.restart_blink();
    let scene = e.paint(r.fonts(), Instant::now()).scene;
    r.render_offscreen(&scene, size, scale).unwrap()
}

fn editor_for(r: &mut Renderer, text: &str, size: (f64, f64)) -> Editor {
    editor(text, options(), size, 1.0, r.fonts())
}

/// `color` drawn over an opaque `background` (straight alpha blend, rounded).
fn over(color: nuce_render::Color, background: nuce_render::Color) -> [u8; 4] {
    let a = f64::from(color.a) / 255.0;
    let mix = |s: u8, d: u8| {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let v = (f64::from(s) * a + f64::from(d) * (1.0 - a)).round() as u8;
        v
    };
    [
        mix(color.r, background.r),
        mix(color.g, background.g),
        mix(color.b, background.b),
        255,
    ]
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
}

fn round(v: f64) -> u32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let r = v.round() as u32;
    r
}

// spec: editor-view/cursor-rendering-and-blinking
#[test]
fn cursor_bar_pixels() {
    let Some(mut r) = common::renderer() else {
        return;
    };
    let mut e = editor_for(&mut r, "", (300.0, 100.0));
    let img = render(&mut r, &mut e, (300, 100), 1.0);
    let (cl, lh) = (
        round(e.layout().content_left),
        round(e.metrics().line_height),
    );
    let cursor = rgba(e.colors().cursor);
    for y in 0..lh {
        for x in cl..cl + 2 {
            assert_eq!(img.pixel(x, y), cursor, "({x},{y})");
        }
        assert_ne!(
            img.pixel(cl + 2, y),
            cursor,
            "the bar is 2 pixels wide, row {y}"
        );
    }
    assert_ne!(img.pixel(cl, lh), cursor, "the bar is one line tall");
}

// spec: editor-view/selection-rendering
#[test]
fn single_line_selection_pixels() {
    let Some(mut r) = common::renderer() else {
        return;
    };
    let mut e = editor_for(&mut r, "hello", (300.0, 100.0));
    e.document_mut().set_selections(
        &[Selection::new(Position::new(0, 1), Position::new(0, 4))],
        0,
    );
    let img = render(&mut r, &mut e, (300, 100), 1.0);
    let (cl, sw) = (e.layout().content_left, e.metrics().space_width);
    let (from, to) = (round(cl + sw), round(cl + 4.0 * sw));
    let c = e.colors();
    // the top pixel row of line 0 has no glyph pixels
    // The scenario excludes the cursor bar at the active end: the bar straddles the boundary,
    // so it covers the last selected pixel column (`to - 1`).
    for x in from..to - 1 {
        assert!(
            near(img.pixel(x, 0), over(c.selection, c.background)),
            "selected x={x}"
        );
    }
    for x in round(cl)..from {
        assert_eq!(img.pixel(x, 0), rgba(c.background), "over `h` x={x}");
    }
}

// spec: editor-view/selection-rendering
#[test]
fn inactive_selection_pixels() {
    let Some(mut r) = common::renderer() else {
        return;
    };
    let mut e = editor_for(&mut r, "hello", (300.0, 100.0));
    e.document_mut().set_selections(
        &[Selection::new(Position::new(0, 1), Position::new(0, 4))],
        0,
    );
    e.set_focus(false);
    let img = render(&mut r, &mut e, (300, 100), 1.0);
    let (cl, sw) = (e.layout().content_left, e.metrics().space_width);
    for x in round(cl + sw)..round(cl + 4.0 * sw) {
        assert!(
            near(
                img.pixel(x, 0),
                over(e.colors().inactive_selection, e.colors().background)
            ),
            "x={x}"
        );
    }
}

// spec: editor-view/selection-rendering
#[test]
fn selection_covers_the_line_break_pixels() {
    let Some(mut r) = common::renderer() else {
        return;
    };
    let mut e = editor_for(&mut r, "ab\ncd", (300.0, 100.0));
    e.document_mut().set_selections(
        &[Selection::new(Position::new(0, 1), Position::new(1, 1))],
        0,
    );
    let img = render(&mut r, &mut e, (300, 100), 1.0);
    let (cl, sw, lh) = (
        e.layout().content_left,
        e.metrics().space_width,
        round(e.metrics().line_height),
    );
    let sel = over(e.colors().selection, e.colors().background);
    // line 0: `b` and just past the end of the line
    assert!(near(img.pixel(round(cl + sw), 0), sel));
    assert!(
        near(img.pixel(round(cl + 2.0 * sw), 0), sel),
        "the line break"
    );
    // line 1: `c` only
    assert!(near(img.pixel(round(cl), lh), sel));
    assert!(!near(img.pixel(round(cl + sw) + 1, lh), sel));
}

// spec: editor-view/current-line-highlight
#[test]
fn current_line_border_rows() {
    let Some(mut r) = common::renderer() else {
        return;
    };
    let mut e = common::editor_themed(
        "a\nb\nc\nd\ne",
        options(),
        (400.0, 200.0),
        1.0,
        r.fonts(),
        "Dark Modern",
    );
    e.document_mut()
        .set_selections(&[Selection::cursor(Position::new(2, 0))], 0);
    let img = render(&mut r, &mut e, (400, 200), 1.0);
    let (cl, lh) = (
        round(e.layout().content_left),
        round(e.metrics().line_height),
    );
    let border = rgba(e.colors().line_highlight_border.unwrap());
    // skip the cursor bar at the left edge and the side borders at the left and right edges
    for x in cl + 3..390 {
        for y in [2 * lh, 2 * lh + 1, 3 * lh - 2, 3 * lh - 1] {
            assert_eq!(img.pixel(x, y), border, "({x},{y})");
        }
        // the rows between are not the border
        assert_ne!(img.pixel(x, 2 * lh + 2), border);
        // other lines have none
        assert_ne!(img.pixel(x, lh), border);
        assert_ne!(img.pixel(x, 3 * lh), border);
    }
    // the gutter is not part of the content area
    assert_ne!(img.pixel(cl - 1, 2 * lh), border);
}

// spec: editor-view/current-line-highlight
#[test]
fn current_line_background_pixels_in_dark_2026() {
    let Some(mut r) = common::renderer() else {
        return;
    };
    let mut e = editor_for(&mut r, "a\nb\nc\nd\ne", (400.0, 200.0));
    e.document_mut()
        .set_selections(&[Selection::cursor(Position::new(2, 0))], 0);
    let img = render(&mut r, &mut e, (400, 200), 1.0);
    let (cl, lh) = (
        round(e.layout().content_left),
        round(e.metrics().line_height),
    );
    let fill = [0x24, 0x25, 0x26, 0xFF];
    // past the glyph `c` and the cursor bar
    for x in cl + 40..390 {
        for y in 2 * lh..3 * lh {
            assert_eq!(img.pixel(x, y), fill, "({x},{y})");
        }
        assert_eq!(img.pixel(x, lh), rgba(e.colors().background));
    }
}

const SAMPLE: &str = "\
fn main() {
    let items = vec![1, 2, 3];
    for item in &items {
        if *item > 1 {
            println!(\"{item}\");
        }

        total += item;
    }
\tlet tab = 1;
}
";

fn golden_scene_editor(r: &mut Renderer) -> Editor {
    let mut e = editor_for(r, SAMPLE, (480.0, 260.0));
    // a multi-line selection from line 2 (`for`) to the middle of line 4; the cursor is at its
    // end, so the guides of that block are highlighted
    e.document_mut().set_selections(
        &[Selection::new(Position::new(2, 4), Position::new(4, 13))],
        0,
    );
    e
}

fn compare(name: &str, actual: &Image) {
    let blocking = common::GOLDENS_COMPARABLE;
    let path = common::golden_dir().join(format!("{name}.png"));
    if blocking && std::env::var_os("NUCE_UPDATE_GOLDENS").is_some_and(|v| v == "1") {
        common::write_png(&path, actual);
        eprintln!("updated golden {}", path.display());
        return;
    }
    if !path.exists() {
        assert!(
            !blocking,
            "missing golden {}; run with NUCE_UPDATE_GOLDENS=1 to create it",
            path.display()
        );
        eprintln!("non-blocking golden {name}: missing {}", path.display());
        return;
    }
    let expected = common::read_png(&path);
    if (actual.width, actual.height) != (expected.width, expected.height) {
        assert!(!blocking, "{name}: size differs from golden");
        return;
    }
    let bad = actual
        .pixels()
        .zip(expected.pixels())
        .filter(|(a, e)| {
            a.iter()
                .zip(e.iter())
                .any(|(a, e)| a.abs_diff(*e) > TOLERANCE)
        })
        .count();
    #[allow(clippy::cast_precision_loss)] // pixel counts are small
    let fraction = bad as f64 / f64::from(actual.width * actual.height);
    if !blocking {
        eprintln!(
            "non-blocking golden {name}: {bad} pixels differ ({:.3}%)",
            fraction * 100.0
        );
        return;
    }
    if fraction > MAX_BAD_FRACTION {
        let out = common::golden_dir().join("output");
        common::write_png(&out.join(format!("{name}.png")), actual);
        panic!(
            "{name}: {bad} pixels ({:.3}%) differ by more than {TOLERANCE}; actual image written to {}",
            fraction * 100.0,
            out.display()
        );
    }
}

// spec: editor-view/selection-rendering
// spec: editor-view/indent-guides
// spec: editor-view/line-numbers
#[test]
fn golden_default_editor() {
    let Some(mut r) = common::software_renderer() else {
        return;
    };
    let mut e = golden_scene_editor(&mut r);
    let img = render(&mut r, &mut e, (480, 260), 1.0);
    // not blank: selection, guide and gutter colors are all present
    let c = e.colors();
    let has = |color| {
        let want = over(color, c.background);
        img.pixels().any(|p| near(p, want))
    };
    assert!(has(c.selection) && has(c.indent_guide_active) && has(c.indent_guide));
    assert!(has(c.line_number) && has(c.line_number_active));
    compare("editor_default", &img);
}

// spec: editor-view/editor-colors-from-the-color-theme
#[test]
fn golden_highlighted_rust() {
    let Some(mut r) = common::software_renderer() else {
        return;
    };
    let text = include_str!("../../nuce-syntax/tests/data/colorize/fixtures/test.rs");
    let mut e = common::syntax_editor(text, "rust", options(), (560.0, 290.0), r.fonts(), true);
    let img = render(&mut r, &mut e, (560, 290), 1.0);
    // keyword, function and string colors from Dark 2026 are all on screen
    let has = |c: [u8; 4]| img.pixels().any(|p| p == c);
    assert!(has([0x56, 0x9C, 0xD6, 0xFF]), "keyword blue");
    assert!(has([0xD2, 0xA8, 0xFF, 0xFF]), "function color");
    assert!(has([0xA5, 0xD6, 0xFF, 0xFF]), "string color");
    compare("editor_rust_highlighted", &img);
}
