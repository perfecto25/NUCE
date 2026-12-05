//! Syntax highlighting in the editor: styled runs from tokens, theme colors, tab alignment,
//! caching, edits.

#![allow(clippy::float_cmp, clippy::format_collect)]

mod common;

use common::{finish_tokenizing, fonts, options, styled_runs, syntax_editor};
use nuce_render::Color;
use std::time::Instant;

const SIZE: (f64, f64) = (600.0, 300.0);

/// The Dark 2026 color VS Code's colorize results give the first token whose text is `text`.
fn expected(results: &str, text: &str) -> Color {
    let at = results
        .find(&format!("\"c\": \"{text}\""))
        .unwrap_or_else(|| panic!("no token {text:?} in the results"));
    let rest = &results[at..];
    let key = "\"2026-dark\": \"";
    let v = &rest[rest.find(key).unwrap() + key.len()..];
    let hex = &v[v.find('#').unwrap() + 1..][..6];
    Color::hex(u32::from_str_radix(hex, 16).unwrap())
}

const RESULTS_RS: &str = include_str!("../../nuce-syntax/tests/data/colorize/results/test_rs.json");

fn color_at(spans: &[(std::ops::Range<usize>, nuce_render::SpanStyle)], byte: usize) -> Color {
    spans
        .iter()
        .find(|(r, _)| r.contains(&byte))
        .unwrap_or_else(|| panic!("no span at {byte}"))
        .1
        .color
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn tokens_are_drawn_in_theme_colors() {
    let mut f = fonts();
    let mut e = syntax_editor("fn main() {}", "rust", options(), SIZE, &mut f, true);
    let scene = e.paint(&mut f, Instant::now()).scene;
    let runs = styled_runs(&scene);
    assert_eq!(runs.len(), 1);
    let (_, _, text, spans) = &runs[0];
    assert_eq!(text, "fn main() {}");
    assert_eq!(color_at(spans, 0), expected(RESULTS_RS, "fn"));
    assert_eq!(color_at(spans, 3), expected(RESULTS_RS, "main"));
    assert_eq!(color_at(spans, 7), expected(RESULTS_RS, "()"));
    // and they are real colors, not all the foreground
    assert_ne!(color_at(spans, 0), e.colors().foreground);
    assert_ne!(color_at(spans, 3), color_at(spans, 0));
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn untokenized_lines_use_the_editor_foreground() {
    let mut f = fonts();
    // a TypeScript document before its worker has produced anything
    let mut e = syntax_editor(
        "let a = 1;\nlet b = 2;",
        "typescript",
        options(),
        SIZE,
        &mut f,
        false,
    );
    let scene = e.paint(&mut f, Instant::now()).scene;
    let runs = styled_runs(&scene);
    assert_eq!(runs.len(), 2);
    for (_, _, text, spans) in &runs {
        assert_eq!(spans.len(), 1, "{text}");
        assert_eq!(spans[0].1.color, e.colors().foreground);
        assert_eq!(spans[0].0, 0..text.len());
    }
    // plaintext has no tokenizer at all
    let mut p = syntax_editor(
        "let a = 1;\nlet b = 2;",
        "plaintext",
        options(),
        SIZE,
        &mut f,
        true,
    );
    assert!(p.tokenizer().is_none());
    let scene = p.paint(&mut f, Instant::now()).scene;
    let runs = styled_runs(&scene);
    assert_eq!(runs.len(), 2);
    for (_, _, text, spans) in &runs {
        assert_eq!(spans.len(), 1);
        assert_eq!(
            spans[0],
            (
                0..text.len(),
                nuce_render::SpanStyle::new(p.colors().foreground)
            )
        );
    }
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn tab_expansion_keeps_token_ranges_aligned() {
    let mut f = fonts();
    let mut o = options();
    o.tab_size = 4;
    let mut e = syntax_editor("\tlet a = 1;", "typescript", o, SIZE, &mut f, true);
    let scene = e.paint(&mut f, Instant::now()).scene;
    let runs = styled_runs(&scene);
    let (x, _, text, spans) = &runs[0];
    assert_eq!(text, "    let a = 1;");
    assert_eq!(*x, e.layout().content_left);
    // `let` starts at visible column 4 (byte 4 of the expanded text, one space wide each)
    let let_span = spans
        .iter()
        .find(|(r, _)| r.start == 4)
        .expect("a span at column 4");
    assert_eq!(let_span.0.end, 7);
    assert_eq!(let_span.1.color, expected(RESULTS_RS, "let"));
    // the tab itself is not drawn in the keyword color
    assert_ne!(color_at(spans, 0), let_span.1.color);
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn a_color_only_change_does_not_reshape() {
    let mut f = fonts();
    let mut e = syntax_editor(
        "let a = 1;\nlet b = 2;",
        "typescript",
        options(),
        SIZE,
        &mut f,
        false,
    );
    let before = e.shape_count();
    assert!(before > 0);
    finish_tokenizing(&mut e, &mut f);
    let scene = e.paint(&mut f, Instant::now()).scene;
    let runs = styled_runs(&scene);
    assert!(runs[0].3.len() > 1, "the line is colored now");
    assert_eq!(
        e.shape_count(),
        before,
        "colors are not part of the shaping key"
    );
}

// spec: editor-view/viewport-only-text-rendering
#[test]
fn edits_keep_their_colors_and_are_retokenized() {
    let mut f = fonts();
    let mut e = syntax_editor("fn main() {}", "rust", options(), SIZE, &mut f, true);
    let fn_color = expected(RESULTS_RS, "fn");
    e.cursors_mut();
    e.execute_type("// ", &mut f, Instant::now());
    // typed at the start: the old tokens were rebased, so `fn` is still keyword-colored
    let runs = styled_runs(&e.paint(&mut f, Instant::now()).scene);
    assert_eq!(runs[0].2, "// fn main() {}");
    assert_eq!(color_at(&runs[0].3, 3), fn_color);
    // the worker catches up: everything is a comment now
    finish_tokenizing(&mut e, &mut f);
    let runs = styled_runs(&e.paint(&mut f, Instant::now()).scene);
    assert_ne!(color_at(&runs[0].3, 3), fn_color);
    assert_eq!(color_at(&runs[0].3, 3), color_at(&runs[0].3, 0));
}

// spec: editor-view/editor-colors-from-the-color-theme
#[test]
fn default_theme_colors() {
    let mut f = fonts();
    let mut e = common::editor("x", options(), SIZE, 1.0, &mut f);
    assert_eq!(e.colors().background, Color::hex(0x12_1314));
    assert_eq!(e.colors().foreground, Color::hex(0xBB_BEBF));
    assert_eq!(
        e.paint(&mut f, Instant::now()).scene.background,
        Color::hex(0x12_1314)
    );
}

// spec: editor-view/editor-colors-from-the-color-theme
#[test]
fn another_theme() {
    let mut f = fonts();
    let e = common::editor_themed("x", options(), SIZE, 1.0, &mut f, "Dark Modern");
    assert_eq!(e.colors().background, Color::hex(0x1F_1F1F));
    assert_eq!(e.colors().foreground, Color::hex(0xCC_CCCC));
    assert_eq!(e.colors().line_number, Color::hex(0x6E_7681));
}
