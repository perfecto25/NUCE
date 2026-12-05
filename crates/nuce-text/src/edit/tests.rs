use super::*;

fn p(l: u32, c: u32) -> Position {
    Position::new(l, c)
}

fn doc(text: &str) -> Document {
    Document::from_text(text, Eol::Lf)
}

fn cursors(d: &mut Document, at: &[(u32, u32)]) {
    let s: Vec<_> = at
        .iter()
        .map(|&(l, c)| Selection::cursor(p(l, c)))
        .collect();
    d.set_selections(&s, 0);
}

fn cursor_positions(d: &Document) -> Vec<Position> {
    d.selections().as_slice().iter().map(|s| s.active).collect()
}

fn type_chars(d: &mut Document, s: &str) {
    for ch in s.chars() {
        d.type_text(&ch.to_string());
    }
}

// spec: text-buffer/typing-and-line-breaks-at-every-selection
#[test]
fn three_cursors_type() {
    let mut d = doc("ab\ncd\nef");
    cursors(&mut d, &[(0, 1), (1, 1), (2, 1)]);
    d.type_text("x");
    assert_eq!(d.text(), "axb\ncxd\nexf");
    assert_eq!(cursor_positions(&d), [p(0, 2), p(1, 2), p(2, 2)]);
}

// spec: text-buffer/typing-and-line-breaks-at-every-selection
#[test]
fn selection_is_replaced() {
    let mut d = doc("hello");
    d.set_selections(&[Selection::new(p(0, 1), p(0, 4))], 0);
    d.type_text("i");
    assert_eq!(d.text(), "hio");
    assert_eq!(cursor_positions(&d), [p(0, 2)]);
}

// spec: text-buffer/typing-and-line-breaks-at-every-selection
#[test]
fn newline_uses_buffer_eol() {
    let mut d = Document::from_text("ab", Eol::CrLf);
    cursors(&mut d, &[(0, 1)]);
    d.type_text("\n");
    assert_eq!(d.text(), "a\r\nb");
    assert_eq!(cursor_positions(&d), [p(1, 0)]);
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn backspace_removes_emoji_with_modifier() {
    let mut d = doc("a👍🏽");
    cursors(&mut d, &[(0, 9)]);
    d.delete_left();
    assert_eq!(d.text(), "a");
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn delete_removes_whole_grapheme_cluster() {
    let mut d = doc("e\u{301}x");
    cursors(&mut d, &[(0, 0)]);
    d.delete_right();
    assert_eq!(d.text(), "x");
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn backspace_at_line_start_joins_lines() {
    let mut d = doc("ab\ncd");
    cursors(&mut d, &[(1, 0)]);
    d.delete_left();
    assert_eq!(d.text(), "abcd");
    assert_eq!(cursor_positions(&d), [p(0, 2)]);
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn delete_at_line_end_joins_next_line_crlf() {
    let mut d = Document::from_text("ab\ncd", Eol::CrLf);
    cursors(&mut d, &[(0, 2)]);
    d.delete_right();
    assert_eq!(d.text(), "abcd");
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn cursors_that_meet_are_merged() {
    let mut d = doc("ab");
    cursors(&mut d, &[(0, 1), (0, 2)]);
    d.delete_left();
    assert_eq!(d.text(), "");
    assert_eq!(cursor_positions(&d), [p(0, 0)]);
    assert_eq!(d.selections().len(), 1);
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn nothing_to_delete() {
    let mut d = doc("ab");
    cursors(&mut d, &[(0, 0)]);
    let v = d.version_id();
    d.delete_left();
    assert_eq!((d.text().as_str(), d.version_id()), ("ab", v));
    cursors(&mut d, &[(0, 2)]);
    d.delete_right();
    assert_eq!((d.text().as_str(), d.version_id()), ("ab", v));
    assert!(!d.can_undo());
}

// Cases from VS Code `cursor.test.ts` ("issue #99629: Emoji modifiers in text treated
// separately when using backspace", plain and ZWJ sequence), which exercise
// `strings.getLeftDeleteOffset`; VS Code has no direct unit table for it. Plus keycap and
// non-emoji cases following the ported algorithm. (input, successive results of backspace).
// spec: text-buffer/delete-left-and-delete-right
#[test]
fn left_delete_offset_table() {
    let cases: &[(&str, &[&str])] = &[
        ("👶🏾", &[""]),
        (
            "👨\u{200D}👩🏽\u{200D}👧\u{200D}👦",
            &["👨\u{200D}👩🏽\u{200D}👧", "👨\u{200D}👩🏽", "👨", ""],
        ),
        ("a\u{FE0F}", &["a"]),
        ("1\u{20E3}", &["1"]),
        ("é", &[""]),
        ("a😀", &["a", ""]),
        ("\u{1F1E6}\u{1F1E7}", &["\u{1F1E6}", ""]),
    ];
    for &(input, steps) in cases {
        let mut s = input.to_owned();
        for want in steps {
            let off = left_delete_offset(s.len(), &s);
            s.truncate(off);
            assert_eq!(s, *want, "input {input:?}");
        }
    }
    assert_eq!(left_delete_offset(0, "abc"), 0);
}

// spec: text-buffer/undo-grouping
#[test]
fn words_and_spaces_group_like_vscode() {
    let mut d = doc("");
    type_chars(&mut d, "abc def");
    d.undo();
    assert_eq!(d.text(), "abc");
    d.undo();
    assert_eq!(d.text(), "");
}

// spec: text-buffer/undo-grouping
#[test]
fn two_spaces_break_the_group() {
    let mut d = doc("");
    type_chars(&mut d, "ab  c");
    let mut seen = Vec::new();
    for _ in 0..3 {
        d.undo();
        seen.push(d.text());
    }
    assert_eq!(seen, ["ab  ", "ab", ""]);
}

// spec: text-buffer/undo-grouping
#[test]
fn switching_from_typing_to_deleting_starts_a_group() {
    let mut d = doc("");
    type_chars(&mut d, "abc");
    d.delete_left();
    d.delete_left();
    assert_eq!(d.text(), "a");
    d.undo();
    assert_eq!(d.text(), "abc");
}

// spec: text-buffer/undo-grouping
#[test]
fn selection_change_ends_a_group() {
    let mut d = doc("");
    d.type_text("a");
    let at = d.selections().primary().active;
    d.set_selections(&[Selection::cursor(at)], 0);
    d.type_text("b");
    d.undo();
    assert_eq!(d.text(), "a");
}

// spec: text-buffer/undo-grouping
#[test]
fn newline_and_line_joining_deletes_start_groups() {
    let mut d = doc("");
    type_chars(&mut d, "ab");
    d.type_text("\n");
    d.type_text("c");
    // "\n" pushes a stop before itself, so "\nc" is one group.
    d.undo();
    assert_eq!(d.text(), "ab");
    d.undo();
    assert_eq!(d.text(), "");

    let mut d = doc("abc\nd");
    cursors(&mut d, &[(1, 1)]);
    d.delete_left(); // removes "d"
    d.delete_left(); // joins lines: new group
    assert_eq!(d.text(), "abc");
    d.undo();
    assert_eq!(d.text(), "abc\n");
    d.undo();
    assert_eq!(d.text(), "abc\nd");
}

// spec: text-buffer/undo-grouping
#[test]
fn consecutive_deletes_share_a_group_and_save_ends_it() {
    let mut d = doc("abcd");
    cursors(&mut d, &[(0, 4)]);
    d.delete_left();
    d.delete_left();
    d.undo();
    assert_eq!(d.text(), "abcd");

    let mut d = doc("");
    d.type_text("a");
    d.mark_saved();
    d.type_text("b");
    d.undo();
    assert_eq!(d.text(), "a");
}

#[test]
fn state_machine_rules() {
    use EditOperationType::{
        DeletingLeft, Other, TypingConsecutiveSpace, TypingFirstSpace, TypingOther,
    };
    assert!(should_push_between(TypingOther, Other));
    assert!(!should_push_between(TypingFirstSpace, TypingOther));
    assert!(should_push_between(TypingConsecutiveSpace, TypingOther));
    assert!(!should_push_between(
        TypingConsecutiveSpace,
        TypingFirstSpace
    ));
    assert!(should_push_between(DeletingLeft, TypingOther));
    assert_eq!(typing_operation(" ", TypingOther), TypingFirstSpace);
    assert_eq!(
        typing_operation(" ", TypingFirstSpace),
        TypingConsecutiveSpace
    );
    assert_eq!(typing_operation("x", TypingFirstSpace), TypingOther);
}

// spec: text-buffer/undo-and-redo-restore-text-and-selections
#[test]
fn multi_cursor_edit_undoes_as_one_step() {
    let mut d = doc("ab\ncd\nef");
    cursors(&mut d, &[(0, 1), (1, 1), (2, 1)]);
    d.type_text("x");
    assert!(d.undo());
    assert_eq!(d.text(), "ab\ncd\nef");
    assert_eq!(cursor_positions(&d), [p(0, 1), p(1, 1), p(2, 1)]);
}

// spec: text-buffer/undo-and-redo-restore-text-and-selections
#[test]
fn redo_after_undo() {
    let mut d = doc("");
    type_chars(&mut d, "abc");
    d.undo();
    assert!(d.redo());
    assert_eq!(d.text(), "abc");
    assert_eq!(cursor_positions(&d), [p(0, 3)]);
}

// spec: text-buffer/undo-and-redo-restore-text-and-selections
#[test]
fn new_edit_clears_redo() {
    let mut d = doc("");
    d.type_text("a");
    d.undo();
    d.type_text("b");
    assert!(!d.redo());
    assert_eq!(d.text(), "b");
}

// spec: text-buffer/undo-and-redo-restore-text-and-selections
#[test]
fn empty_stacks_change_nothing() {
    let mut d = doc("x");
    let v = d.version_id();
    assert!(!d.undo());
    assert!(!d.redo());
    assert_eq!((d.text().as_str(), d.version_id()), ("x", v));
}

// spec: text-buffer/version-ids-and-dirty-state
#[test]
fn undoing_back_to_the_saved_state_clears_dirty() {
    let mut d = doc("a");
    let (v, alt) = (d.version_id(), d.alternative_version_id());
    d.type_text("x");
    assert!(d.is_dirty());
    d.undo();
    assert!(d.version_id() > v);
    assert_eq!(d.alternative_version_id(), alt);
    assert!(!d.is_dirty());
}

// spec: text-buffer/version-ids-and-dirty-state
#[test]
fn save_records_a_new_clean_state() {
    let mut d = doc("");
    d.type_text("x");
    d.mark_saved();
    assert!(!d.is_dirty());
    d.type_text("y");
    d.undo();
    assert!(!d.is_dirty());
    d.undo();
    assert!(d.is_dirty());
}

// spec: text-buffer/change-end-of-line-sequence
#[test]
fn switch_lf_to_crlf_and_undo() {
    let mut d = doc("a\nb");
    d.set_eol(Eol::CrLf);
    assert_eq!(d.text(), "a\r\nb");
    assert!(d.is_dirty());
    d.undo();
    assert_eq!(d.text(), "a\nb");
    assert_eq!(d.eol(), Eol::Lf);
    assert!(!d.is_dirty());
    assert!(d.redo());
    assert_eq!((d.text().as_str(), d.eol()), ("a\r\nb", Eol::CrLf));
}

// spec: text-buffer/change-end-of-line-sequence
#[test]
fn setting_the_current_eol_changes_nothing() {
    let mut d = doc("a\nb");
    let v = d.version_id();
    d.set_eol(Eol::Lf);
    assert_eq!(d.version_id(), v);
    assert!(!d.can_undo());
    assert!(!d.is_dirty());
}

#[test]
fn eol_change_between_edits_undoes_in_order() {
    let mut d = doc("a");
    cursors(&mut d, &[(0, 1)]);
    d.type_text("\n");
    d.set_eol(Eol::CrLf);
    d.type_text("\n");
    assert_eq!(d.text(), "a\r\n\r\n");
    d.undo();
    d.undo();
    assert_eq!(d.text(), "a\n");
    d.undo();
    assert_eq!(d.text(), "a");
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn overlapping_left_deletes_drop_the_higher_cursor_edit() {
    // Cursors inside and after one emoji cluster: the later one loses and is removed.
    let mut d = doc("👍🏽");
    cursors(&mut d, &[(0, 4), (0, 8)]);
    d.delete_left();
    assert_eq!(d.text(), "🏽");
    assert_eq!(cursor_positions(&d), [p(0, 0)]);
    d.undo();
    assert_eq!(d.text(), "👍🏽");
    assert_eq!(cursor_positions(&d), [p(0, 4), p(0, 8)]);
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn overlapping_right_deletes_drop_the_higher_cursor_edit() {
    let mut d = doc("e\u{301}x");
    cursors(&mut d, &[(0, 0), (0, 1)]);
    d.delete_right();
    assert_eq!(d.text(), "x");
    assert_eq!(cursor_positions(&d), [p(0, 0)]);
    // Same with a cursor after the cluster that keeps its own delete.
    let mut d = doc("e\u{301}xy");
    cursors(&mut d, &[(0, 0), (0, 1), (0, 4)]);
    d.delete_right();
    assert_eq!(d.text(), "x");
    assert_eq!(cursor_positions(&d), [p(0, 0), p(0, 1)]);
}

// spec: text-buffer/delete-left-and-delete-right
#[test]
fn four_cursors_in_a_zwj_sequence_leave_one_cursor() {
    let mut d = doc("a👨\u{200D}👩🏽b");
    d.set_selections(&[5, 8, 12, 16].map(|c| Selection::cursor(p(0, c))), 3);
    d.delete_left();
    assert_eq!(d.text(), "a👩🏽b");
    assert_eq!(cursor_positions(&d), [p(0, 1)]);
    d.undo();
    assert_eq!(d.text(), "a👨\u{200D}👩🏽b");
    assert_eq!(d.selections().len(), 4);
    assert_eq!(d.selections().primary_index(), 3);
}

// spec: text-buffer/undo-grouping
#[test]
fn delete_with_nothing_to_remove_ends_the_group() {
    let mut d = doc("");
    d.type_text("a");
    d.delete_right();
    d.type_text("b");
    d.undo();
    assert_eq!(d.text(), "a");
}

// spec: text-buffer/undo-grouping
#[test]
fn set_selections_keeps_the_previous_edit_kind() {
    let mut d = doc("");
    d.type_text(" ");
    let at = d.selections().primary().active;
    d.set_selections(&[Selection::cursor(at)], 0);
    d.type_text(" "); // still a consecutive space
    d.type_text("x");
    d.undo();
    assert_eq!(d.text(), "  ");
    d.undo();
    assert_eq!(d.text(), " ");
}

#[derive(Clone, Copy)]
enum S {
    Sel(u32, u32),
    Type(&'static str),
    Left(usize),
    Right(usize),
    Undo,
    Eol,
}

/// (step, expected line number, expected line content, expected cursor (line, column)).
type Case = (S, u32, &'static str, (u32, u32));

fn run_undo_stops(initial: &str, steps: &[Case]) {
    let mut d = doc(initial);
    for &(step, line, content, (cl, cc)) in steps {
        match step {
            S::Sel(l, c) => cursors(&mut d, &[(l, c)]),
            S::Type(s) => type_chars(&mut d, s),
            S::Left(n) => (0..n).for_each(|_| d.delete_left()),
            S::Right(n) => (0..n).for_each(|_| d.delete_right()),
            S::Undo => {
                d.undo();
            }
            S::Eol => d.set_eol(Eol::CrLf),
        }
        assert_eq!(d.buffer().line(line), content);
        assert_eq!(
            cursor_positions(&d),
            [p(cl, cc)],
            "cursor after {content:?}"
        );
    }
}

// Ported from VS Code `cursor.test.ts` `suite('Undo stops')` (1-based selections converted to
// 0-based), asserting the line and the cursor after every step.
// spec: text-buffer/undo-grouping
#[test]
fn vscode_undo_stops_table() {
    use S::{Eol, Left, Right, Sel, Type, Undo};
    const INIT: &str = "A  line\nAnother line";
    let typing_and_deleting =
        |del: fn(usize) -> S, line: &'static str, cur: (u32, u32)| -> Vec<Case> {
            vec![
                (Sel(0, 2), 0, "A  line", (0, 2)),
                (Type("first"), 0, "A first line", (0, 7)),
                (del(2), 0, line, cur),
                (Undo, 0, "A first line", (0, 7)),
                (Undo, 0, "A  line", (0, 2)),
            ]
        };
    // 'there is an undo stop between typing and deleting left' / '... deleting right'
    run_undo_stops(INIT, &typing_and_deleting(Left, "A fir line", (0, 5)));
    run_undo_stops(INIT, &typing_and_deleting(Right, "A firstine", (0, 7)));
    // 'there is an undo stop between deleting left and typing'
    run_undo_stops(
        INIT,
        &[
            (Sel(1, 7), 1, "Another line", (1, 7)),
            (Left(7), 1, " line", (1, 0)),
            (Type("Second"), 1, "Second line", (1, 6)),
            (Undo, 1, " line", (1, 0)),
            (Undo, 1, "Another line", (1, 7)),
        ],
    );
    // 'there is an undo stop between deleting left and deleting right'
    run_undo_stops(
        INIT,
        &[
            (Sel(1, 7), 1, "Another line", (1, 7)),
            (Left(7), 1, " line", (1, 0)),
            (Right(5), 1, "", (1, 0)),
            (Undo, 1, " line", (1, 0)),
            (Undo, 1, "Another line", (1, 7)),
        ],
    );
    // 'there is an undo stop between deleting right and typing'
    run_undo_stops(
        INIT,
        &[
            (Sel(1, 8), 1, "Another line", (1, 8)),
            (Right(4), 1, "Another ", (1, 8)),
            (Type("text"), 1, "Another text", (1, 12)),
            (Undo, 1, "Another ", (1, 8)),
            (Undo, 1, "Another line", (1, 8)),
        ],
    );
    // 'there is an undo stop between deleting right and deleting left'
    run_undo_stops(
        INIT,
        &[
            (Sel(1, 8), 1, "Another line", (1, 8)),
            (Right(4), 1, "Another ", (1, 8)),
            (Left(6), 1, "An", (1, 2)),
            (Undo, 1, "Another ", (1, 8)),
            (Undo, 1, "Another line", (1, 8)),
        ],
    );
    // 'inserts undo stop when typing space'
    run_undo_stops(
        INIT,
        &[
            (Sel(0, 2), 0, "A  line", (0, 2)),
            (
                Type("first and interesting"),
                0,
                "A first and interesting line",
                (0, 23),
            ),
            (Undo, 0, "A first and line", (0, 11)),
            (Undo, 0, "A first line", (0, 7)),
            (Undo, 0, "A  line", (0, 2)),
        ],
    );
    // 'can undo typing and EOL change in one undo stop', adapted: Nuce's `set_eol` is its own
    // group (workbench ChangeEOLAction pushes a stack element), so two undos are needed.
    run_undo_stops(
        INIT,
        &[
            (Sel(0, 2), 0, "A  line", (0, 2)),
            (Type("first"), 0, "A first line", (0, 7)),
            (Eol, 0, "A first line", (0, 7)),
            (Undo, 0, "A first line", (0, 7)),
            (Undo, 0, "A  line", (0, 2)),
        ],
    );
    // 'there is a single undo stop for consecutive whitespaces'
    run_undo_stops(
        "",
        &[
            (Type("ab  cd"), 0, "ab  cd", (0, 6)),
            (Undo, 0, "ab  ", (0, 4)),
            (Undo, 0, "ab", (0, 2)),
            (Undo, 0, "", (0, 0)),
        ],
    );
    // 'there is no undo stop after a single whitespace'
    run_undo_stops(
        "",
        &[
            (Type("ab cd"), 0, "ab cd", (0, 5)),
            (Undo, 0, "ab", (0, 2)),
            (Undo, 0, "", (0, 0)),
        ],
    );
}

// Port of VS Code `cursor.test.ts` 'issue #93585: Undo multi cursor edit corrupts document'
// (selections given in reverse order).
// spec: text-buffer/undo-grouping
#[test]
fn vscode_issue_93585_undo_multi_cursor_edit() {
    let mut d = doc("hello world\nhello world");
    d.set_selections(
        &[
            Selection::new(p(1, 6), p(1, 11)),
            Selection::new(p(0, 6), p(0, 11)),
        ],
        0,
    );
    d.type_text("no");
    assert_eq!(d.text(), "hello no\nhello no");
    d.undo();
    assert_eq!(d.text(), "hello world\nhello world");
}

// ---- Task 2.4: randomized test against a String model ----

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }
}

/// Byte offset of a position in a plain LF string.
fn model_offset(text: &str, pos: Position) -> usize {
    let mut off = 0;
    for (i, line) in text.split('\n').enumerate() {
        if i == pos.line as usize {
            return off + pos.column as usize;
        }
        off += line.len() + 1;
    }
    unreachable!("position inside the model text")
}

fn model_apply(text: &str, sels: &[Selection], op: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    // (start, end, selection index, replacement)
    let mut edits: Vec<(usize, usize, usize, String)> = sels
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (a, b) = (model_offset(text, s.start()), model_offset(text, s.end()));
            if op != "left" && op != "right" {
                return (a, b, i, op.to_owned());
            }
            if a != b {
                return (a, b, i, String::new());
            }
            if op == "left" {
                (left_delete_offset(a, text), a, i, String::new())
            } else {
                let g = text[a..].graphemes(true).next().map_or(0, str::len);
                (a, a + g, i, String::new())
            }
        })
        .collect();
    if op == "left" || op == "right" {
        // The cursor with the higher index loses when delete ranges overlap.
        loop {
            let mut order: Vec<(usize, usize, usize)> = edits
                .iter()
                .filter(|e| e.0 != e.1)
                .map(|e| (e.0, e.1, e.2))
                .collect();
            order.sort_unstable();
            let Some(loser) = order
                .windows(2)
                .find(|w| w[1].0 < w[0].1)
                .map(|w| w[0].2.max(w[1].2))
            else {
                break;
            };
            edits.retain(|e| e.2 != loser);
        }
    }
    edits.sort();
    let mut out = text.to_owned();
    for (a, b, _, t) in edits.into_iter().rev() {
        out.replace_range(a..b, &t);
    }
    out
}

fn random_run(seed: u64) {
    const INSERTS: [&str; 8] = ["a", "b", " ", "\n", "é", "xy", "👍🏽", "e\u{301}"];
    let mut rng = Rng(seed);
    let initial = "hello\nwörld\n\nend";
    let mut d = doc(initial);
    let initial_alt = d.alternative_version_id();
    let mut model = initial.to_owned();
    let mut before: Vec<(String, u64)> = Vec::new();
    let mut redo_m: Vec<(String, u64)> = Vec::new();

    for _ in 0..10_000 {
        let groups = d.undo_len();
        let version = d.version_id();
        let sels: Vec<Selection> = d.selections().as_slice().to_vec();
        let (cur, alt) = (model.clone(), d.alternative_version_id());
        match rng.below(10) {
            0..=3 => {
                let t = INSERTS[rng.below(INSERTS.len())];
                d.type_text(t);
                model = model_apply(&cur, &sels, t);
            }
            4 | 5 => {
                d.delete_left();
                model = model_apply(&cur, &sels, "left");
            }
            6 => {
                d.delete_right();
                model = model_apply(&cur, &sels, "right");
            }
            7 => {
                let lines: Vec<&str> = model.split('\n').collect();
                let n = 1 + rng.below(3);
                let new: Vec<Selection> = (0..n)
                    .map(|_| {
                        let mut pos = || {
                            let l = rng.below(lines.len());
                            let chars: Vec<usize> = lines[l]
                                .char_indices()
                                .map(|(i, _)| i)
                                .chain([lines[l].len()])
                                .collect();
                            p(
                                u32::try_from(l).unwrap(),
                                u32::try_from(chars[rng.below(chars.len())]).unwrap(),
                            )
                        };
                        Selection::new(pos(), pos())
                    })
                    .collect();
                d.set_selections(&new, 0);
            }
            8 => {
                if d.undo() {
                    let (t, a) = before.pop().expect("model undo stack");
                    redo_m.push((cur.clone(), alt));
                    model = t;
                    assert_eq!(d.alternative_version_id(), a);
                }
                assert_eq!(d.text(), model);
                continue;
            }
            _ => {
                if d.redo() {
                    let (t, a) = redo_m.pop().expect("model redo stack");
                    before.push((cur.clone(), alt));
                    model = t;
                    assert_eq!(d.alternative_version_id(), a);
                }
                assert_eq!(d.text(), model);
                continue;
            }
        }
        if d.version_id() != version {
            redo_m.clear();
            if d.undo_len() > groups {
                before.push((cur.clone(), alt));
            }
        }
        assert_eq!(d.text(), model, "seed {seed}, cur {cur:?}, sels {sels:?}");
        assert_eq!(d.is_dirty(), d.alternative_version_id() != initial_alt);
    }
    while d.undo() {}
    assert_eq!(d.text(), initial);
    assert_eq!(d.alternative_version_id(), initial_alt);
    assert!(!d.is_dirty());
}

// spec: text-buffer/undo-and-redo-restore-text-and-selections
#[test]
fn randomized_edit_undo_redo_matches_string_model() {
    for seed in [0x9E37_79B9_7F4A_7C15, 0xDEAD_BEEF_CAFE_F00D, 42] {
        random_run(seed);
    }
}

#[test]
fn line_edits_follow_typing_paste_and_undo() {
    let mut d = doc("ab\ncd\nef");
    cursors(&mut d, &[(1, 1)]);
    d.type_text("x");
    assert_eq!(
        d.take_line_edits(),
        [LineEdit {
            start_line: 1,
            old_line_count: 1,
            new_line_count: 1
        }]
    );
    assert!(d.take_line_edits().is_empty());
    d.type_text("\n");
    assert_eq!(
        d.take_line_edits(),
        [LineEdit {
            start_line: 1,
            old_line_count: 1,
            new_line_count: 2
        }]
    );
    assert!(d.undo());
    assert_eq!(d.take_line_edits().len(), 1);
    // undo of a group made of two edit batches is one spanning change
    d.type_text("y");
    d.type_text("z");
    let _ = d.take_line_edits();
    assert!(d.undo());
    let edits = d.take_line_edits();
    assert_eq!(edits.len(), 1);
    assert_eq!(d.text(), "ab\ncxd\nef");
    // two cursors, edits ascending in post-earlier coordinates
    cursors(&mut d, &[(0, 0), (2, 0)]);
    d.type_text("\n");
    assert_eq!(
        d.take_line_edits(),
        [
            LineEdit {
                start_line: 0,
                old_line_count: 1,
                new_line_count: 2
            },
            LineEdit {
                start_line: 3,
                old_line_count: 1,
                new_line_count: 2
            },
        ]
    );
}

// --- content changes ---

/// Replays each batch on the text before it and checks that it yields the batch's own
/// `buffer_after`; returns the text after the last batch.
fn replay(before: &str, eol: Eol, batches: &[ContentChangeBatch]) -> String {
    let mut text = before.to_owned();
    for b in batches {
        let mut buf = TextBuffer::from_text(&text, eol);
        buf.apply_edits(&b.edits)
            .expect("recorded edits are valid in the pre-batch coordinates");
        assert_eq!(buf.text(), b.buffer_after.text());
        text = buf.text();
    }
    text
}

fn recording(text: &str) -> Document {
    let mut d = doc(text);
    d.enable_content_changes();
    d
}

#[test]
fn content_changes_are_off_unless_enabled() {
    let mut d = doc("ab");
    cursors(&mut d, &[(0, 1)]);
    d.type_text("x");
    assert!(d.take_content_changes().is_empty());
    d.enable_content_changes();
    d.type_text("y");
    assert_eq!(d.take_content_changes().len(), 1);
    assert!(d.take_content_changes().is_empty());
}

#[test]
fn content_changes_of_typing_with_several_cursors() {
    let mut d = recording("ab\ncd\nef");
    cursors(&mut d, &[(0, 1), (1, 1), (2, 1)]);
    d.type_text("x");
    let batches = d.take_content_changes();
    assert_eq!(batches.len(), 1);
    assert_eq!(
        batches[0].edits,
        [
            (Range::new(p(0, 1), p(0, 1)), "x".to_owned()),
            (Range::new(p(1, 1), p(1, 1)), "x".to_owned()),
            (Range::new(p(2, 1), p(2, 1)), "x".to_owned()),
        ]
    );
    assert_eq!(batches[0].buffer_after.text(), "axb\ncxd\nexf");
    assert_eq!(replay("ab\ncd\nef", Eol::Lf, &batches), "axb\ncxd\nexf");
}

#[test]
fn content_changes_use_validated_ranges_and_the_buffer_eol() {
    let mut d = Document::from_text("ab\r\ncd", Eol::CrLf);
    d.enable_content_changes();
    d.set_selections(&[Selection::new(p(0, 1), p(1, 1))], 0);
    d.paste(&ClipboardData::plain("x\ny".to_owned()));
    let batches = d.take_content_changes();
    assert_eq!(batches.len(), 1);
    assert_eq!(
        batches[0].edits,
        [(Range::new(p(0, 1), p(1, 1)), "x\r\ny".to_owned())]
    );
    assert_eq!(batches[0].buffer_after.text(), "ax\r\nyd");
}

#[test]
fn content_changes_of_delete_cut_and_paste() {
    let mut d = recording("hello world\nsecond");
    cursors(&mut d, &[(0, 5)]);
    d.delete_left();
    d.delete_right();
    d.set_selections(&[Selection::new(p(1, 0), p(1, 3))], 0);
    let clip = d.cut();
    d.paste(&clip);
    let batches = d.take_content_changes();
    assert_eq!(batches.len(), 4);
    assert_eq!(
        batches[0].edits,
        [(Range::new(p(0, 4), p(0, 5)), String::new())]
    );
    assert_eq!(
        batches[2].edits,
        [(Range::new(p(1, 0), p(1, 3)), String::new())]
    );
    assert_eq!(
        batches[3].edits,
        [(Range::new(p(1, 0), p(1, 0)), "sec".to_owned())]
    );
    assert_eq!(replay("hello world\nsecond", Eol::Lf, &batches), d.text());
}

#[test]
fn content_changes_of_undo_and_redo() {
    let mut d = recording("ab\ncd");
    cursors(&mut d, &[(0, 1), (1, 1)]);
    d.type_text("x");
    d.type_text("y");
    let typed = d.take_content_changes();
    assert_eq!(typed.len(), 2);
    let after_typing = replay("ab\ncd", Eol::Lf, &typed);
    assert_eq!(after_typing, "axyb\ncxyd");

    // one undo group made of two batches: two batches back, each replayable in turn
    assert!(d.undo());
    let undone = d.take_content_changes();
    assert_eq!(undone.len(), 2);
    assert_eq!(replay(&after_typing, Eol::Lf, &undone), "ab\ncd");
    assert_eq!(d.text(), "ab\ncd");

    assert!(d.redo());
    let redone = d.take_content_changes();
    assert_eq!(redone.len(), 2);
    assert_eq!(replay("ab\ncd", Eol::Lf, &redone), after_typing);
    assert_eq!(d.text(), after_typing);
}

#[test]
fn eol_changes_record_no_content_change() {
    let mut d = recording("ab\ncd");
    d.set_eol(Eol::CrLf);
    assert!(d.undo());
    assert!(d.redo());
    assert!(d.take_content_changes().is_empty());
    // the line count a consumer tracks is untouched
    assert_eq!(d.buffer().line_count(), 2);
}

#[test]
fn noop_edits_record_nothing() {
    let mut d = recording("ab");
    cursors(&mut d, &[(0, 0)]);
    d.delete_left();
    assert!(d.take_content_changes().is_empty());
}

// spec: text-buffer/content-change-records
#[test]
fn scenario_typing_and_undo_are_recorded() {
    let mut d = recording("ab");
    cursors(&mut d, &[(0, 1)]);
    d.type_text("x");
    assert!(d.undo());
    let b = d.take_content_changes();
    assert_eq!(b.len(), 2);
    assert_eq!(b[0].edits, [(Range::new(p(0, 1), p(0, 1)), "x".to_owned())]);
    assert_eq!(b[0].buffer_after.text(), "axb");
    assert_eq!(b[1].edits, [(Range::new(p(0, 1), p(0, 2)), String::new())]);
    assert_eq!(b[1].buffer_after.text(), "ab");
}

// spec: text-buffer/content-change-records
#[test]
fn scenario_multi_cursor_batch() {
    let mut d = recording("ab\ncd");
    cursors(&mut d, &[(0, 0), (1, 0)]);
    d.type_text("z");
    let b = d.take_content_changes();
    assert_eq!(b.len(), 1);
    assert_eq!(
        b[0].edits,
        [
            (Range::new(p(0, 0), p(0, 0)), "z".to_owned()),
            (Range::new(p(1, 0), p(1, 0)), "z".to_owned()),
        ]
    );
}

// spec: text-buffer/content-change-records
#[test]
fn scenario_off_by_default() {
    let mut d = doc("ab");
    cursors(&mut d, &[(0, 1)]);
    d.type_text("x");
    assert!(d.take_content_changes().is_empty());
    d.enable_content_changes();
    d.disable_content_changes();
    d.type_text("y");
    assert!(d.take_content_changes().is_empty());
}
