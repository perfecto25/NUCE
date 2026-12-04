//! Seeded randomized check that the wrap view model stays in sync with the text through every
//! editing command: after each step every view line span equals a fresh editor's.

#![allow(
    clippy::cast_possible_truncation,
    clippy::many_single_char_names,
    clippy::format_collect,
    clippy::similar_names
)]

mod common;

use common::{fonts, options};
use nuce_editor::{ClipboardRequest, Editor, EditorOptions, ViewModel, WordWrap};
use nuce_render::Fonts;
use nuce_text::{Document, Eol, Position, Selection};
use std::time::Instant;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

fn opts() -> EditorOptions {
    EditorOptions {
        word_wrap: WordWrap::WordWrapColumn,
        word_wrap_column: 8,
        ..options()
    }
}

const PIECES: &[&str] = &[
    "a",
    "bb ",
    "c d e f g h",
    "\n",
    "\r\n",
    "\t",
    "é",
    "e\u{301}",
    "中文字",
    "  x\ny z w\n",
    "\r",
    "long word here and more\nnext",
];

fn check(e: &Editor, eol: Eol, what: &str) {
    let text = e.document().text();
    let mut fresh = Editor::new(Document::from_text(&text, eol), opts());
    fresh.set_size(800.0, 400.0, 1.0);
    let (a, b) = (e.document().buffer(), fresh.document().buffer());
    let (va, vb) = (e.view(), fresh.view());
    assert_eq!(
        va.view_line_count(a),
        vb.view_line_count(b),
        "{what}: count; text={text:?}"
    );
    for v in 0..vb.view_line_count(b) {
        assert_eq!(
            va.view_line_span(a, v),
            vb.view_line_span(b, v),
            "{what}: line {v}; text={text:?}"
        );
    }
}

fn pos(r: &mut Rng, e: &Editor) -> Position {
    let b = e.document().buffer();
    let l = r.below(b.line_count() as usize) as u32;
    let t = b.line(l).to_string();
    let bounds: Vec<u32> = t
        .char_indices()
        .map(|(i, _)| i as u32)
        .chain(std::iter::once(t.len() as u32))
        .collect();
    Position::new(l, bounds[r.below(bounds.len())])
}

fn run(seed: u64, steps: usize, f: &mut Fonts) {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let eol = if seed.is_multiple_of(2) {
        Eol::CrLf
    } else {
        Eol::Lf
    };
    let init: String = (0..30)
        .map(|i| format!("line {i} aaa bbb ccc ddd\n"))
        .collect();
    let mut e = Editor::new(Document::from_text(&init, eol), opts());
    e.set_size(800.0, 400.0, 1.0);
    e.set_focus(true);
    let _ = e.paint(f, Instant::now());
    let now = Instant::now;
    for step in 0..steps {
        let op = r.below(12);
        let what = format!("seed {seed} step {step} op {op}");
        match op {
            0 | 1 => {
                let n = 1 + r.below(3);
                let sels: Vec<Selection> = (0..n)
                    .map(|_| {
                        let a = pos(&mut r, &e);
                        let b = if r.below(2) == 0 { a } else { pos(&mut r, &e) };
                        Selection::new(a, b)
                    })
                    .collect();
                e.document_mut().set_selections(&sels, 0);
            }
            2 | 3 => {
                e.execute_type(PIECES[r.below(PIECES.len())], f, now());
            }
            4 => {
                e.execute("deleteLeft", f, now());
            }
            5 => {
                e.execute("deleteRight", f, now());
            }
            6 => {
                let rr = e.execute("editor.action.clipboardCutAction", f, now());
                if let Some(ClipboardRequest::Write { text }) = rr.clipboard
                    && r.below(2) == 0
                {
                    e.paste_text(Some(text), f, now());
                }
            }
            7 => {
                let rr = e.execute("editor.action.clipboardCopyAction", f, now());
                if let Some(ClipboardRequest::Write { text }) = rr.clipboard {
                    e.paste_text(Some(text), f, now());
                }
            }
            8 => {
                let t = PIECES[r.below(PIECES.len())];
                e.paste_text(Some(format!("{t}{t}")), f, now());
            }
            9 => {
                e.execute("undo", f, now());
            }
            10 => {
                e.execute("redo", f, now());
            }
            _ => {
                for _ in 0..r.below(5) {
                    e.execute_type(PIECES[r.below(4)], f, now());
                }
            }
        }
        check(&e, eol, &what);
    }
}

// spec: editor-view/editing-commands
#[test]
fn random_edit_sequences_keep_the_wrap_in_sync() {
    let mut f = fonts();
    for seed in 1..=8 {
        run(seed, 45, &mut f);
    }
}
