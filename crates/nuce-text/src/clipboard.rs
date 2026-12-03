//! Clipboard text: copy data computation and paste distribution (no system clipboard).
//!
//! Ports VS Code's `viewModelImpl.getPlainTextToCopy` (with `editor.emptySelectionClipboard` =
//! true) and the distribution rules of `cursorTypeEditOperations.PasteOperation` with
//! `editor.multiCursorPaste` = `spread`.

use crate::buffer::TextBuffer;
use crate::codec::{self, Eol};
use crate::position::{Position, Range, Selection};

/// What copy puts on the clipboard.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardData {
    /// The clipboard text: the contributions joined with the buffer EOL.
    pub text: String,
    /// The individual contributions, kept only when there is more than one (VS Code passes the
    /// array only for several contributions); `None` otherwise.
    pub multicursor_text: Option<Vec<String>>,
    /// True when exactly one selection existed and it was empty (a whole-line copy).
    pub from_empty_selection: bool,
}

impl ClipboardData {
    /// Plain text from outside the editor: no multi-cursor text, not from an empty selection.
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            multicursor_text: None,
            from_empty_selection: false,
        }
    }
}

/// Splits on `\r\n`, `\r` and `\n` (VS Code `strings.splitLines`).
#[must_use]
pub fn split_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'\r' => {
                out.push(&text[start..i]);
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                start = i + 1;
            }
            b'\n' => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&text[start..]);
    out
}

/// `getPlainTextToCopy`: `selections` must be sorted (document order).
#[must_use]
pub fn copy_data(buffer: &TextBuffer, selections: &[Selection]) -> ClipboardData {
    let eol = buffer.eol().as_str();
    let mut parts: Vec<String> = Vec::new();
    let mut prev_line: Option<u32> = None;
    for s in selections {
        let r = s.range();
        if r.is_empty() {
            if prev_line != Some(r.start.line) {
                parts.push(format!("{}{eol}", buffer.line(r.start.line)));
            }
        } else {
            parts.push(buffer.text_in_range(r));
        }
        prev_line = Some(r.start.line);
    }
    ClipboardData {
        text: parts.join(eol),
        from_empty_selection: selections.len() == 1 && selections[0].is_empty(),
        multicursor_text: (parts.len() > 1).then_some(parts),
    }
}

/// Delete ranges for cut (`DeleteOperations.cut`), one per selection.
pub(crate) fn cut_ranges(buffer: &TextBuffer, selections: &[Selection]) -> Vec<Range> {
    let mut last_cut_end_line: Option<u32> = None;
    selections
        .iter()
        .map(|s| {
            if !s.is_empty() {
                return s.range();
            }
            let line = s.active.line;
            let range = if line + 1 < buffer.line_count() {
                // A line in the middle: the line with its line break.
                Range::new(Position::new(line, 0), Position::new(line + 1, 0))
            } else if line > 0 && last_cut_end_line != Some(line) {
                // The last line of a multi-line buffer: the preceding line break and the line.
                Range::new(
                    Position::new(line - 1, buffer.line_len(line - 1)),
                    Position::new(line, buffer.line_len(line)),
                )
            } else {
                // The only line (or one touched by the previous cut): its content.
                Range::new(
                    Position::new(line, 0),
                    Position::new(line, buffer.line_len(line)),
                )
            };
            last_cut_end_line = Some(range.end.line);
            range
        })
        .collect()
}

/// `_distributePasteToCursors` with `multiCursorPaste` = `spread`: the text each selection
/// receives, or `None` when every selection gets the full text.
pub(crate) fn distribute(selection_count: usize, data: &ClipboardData) -> Option<Vec<String>> {
    if selection_count == 1 {
        return None;
    }
    if let Some(m) = &data.multicursor_text
        && m.len() == selection_count
    {
        return Some(m.clone());
    }
    if data.from_empty_selection {
        return None;
    }
    let mut text = data.text.as_str();
    text = text.strip_suffix('\n').unwrap_or(text);
    text = text.strip_suffix('\r').unwrap_or(text);
    let lines = split_lines(text);
    (lines.len() == selection_count).then(|| lines.into_iter().map(str::to_owned).collect())
}

/// True when the text's only line break is at its very end (after EOL normalization).
pub(crate) fn only_line_break_at_end(text: &str) -> bool {
    let lf = codec::normalize_eol(text, Eol::Lf);
    lf.find('\n').is_some_and(|i| i + 1 == lf.len()) || (lf.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Document;

    fn p(l: u32, c: u32) -> Position {
        Position::new(l, c)
    }

    fn doc_with(text: &str, eol: Eol, sels: &[Selection]) -> Document {
        let mut d = Document::from_text(text, eol);
        d.set_selections(sels, 0);
        d
    }

    fn cur(l: u32, c: u32) -> Selection {
        Selection::cursor(p(l, c))
    }

    fn cursors(d: &Document) -> Vec<Position> {
        d.selections().as_slice().iter().map(|s| s.active).collect()
    }

    fn from_empty(text: &str) -> ClipboardData {
        ClipboardData {
            from_empty_selection: true,
            ..ClipboardData::plain(text)
        }
    }

    // spec: text-buffer/copy-and-cut-text
    #[test]
    fn empty_selection_copies_the_whole_line() {
        let d = doc_with("ab\ncd", Eol::Lf, &[cur(0, 1)]);
        let c = d.copy();
        assert_eq!(c.text, "ab\n");
        assert!(c.from_empty_selection);
        assert_eq!(c.multicursor_text, None);
    }

    // spec: text-buffer/copy-and-cut-text
    #[test]
    fn multi_selection_copy() {
        let sels = [
            Selection::new(p(0, 0), p(0, 1)),
            Selection::new(p(1, 0), p(1, 1)),
        ];
        let c = doc_with("ab\ncd", Eol::Lf, &sels).copy();
        assert_eq!(c.text, "a\nc");
        assert_eq!(
            c.multicursor_text,
            Some(vec!["a".to_owned(), "c".to_owned()])
        );
        assert!(!c.from_empty_selection);
    }

    // spec: text-buffer/copy-and-cut-text
    #[test]
    fn empty_selections_copy_each_line_once() {
        // Two cursors on one line, one on another: lines copied once each, joined with EOL.
        let c = doc_with("ab\ncd\nef", Eol::CrLf, &[cur(0, 0), cur(0, 2), cur(2, 1)]).copy();
        assert_eq!(c.text, "ab\r\n\r\nef\r\n");
        assert_eq!(
            c.multicursor_text,
            Some(vec!["ab\r\n".to_owned(), "ef\r\n".to_owned()])
        );
        assert!(!c.from_empty_selection);
    }

    // spec: text-buffer/copy-and-cut-text
    #[test]
    fn cut_of_an_empty_selection_removes_the_line() {
        let mut d = doc_with("ab\ncd", Eol::Lf, &[cur(1, 1)]);
        let c = d.cut();
        assert_eq!(d.text(), "ab");
        assert_eq!(c.text, "cd\n");
        assert_eq!(cursors(&d), [p(0, 2)]);
        assert!(d.undo());
        assert_eq!(d.text(), "ab\ncd");
        assert_eq!(cursors(&d), [p(1, 1)]);
    }

    // spec: text-buffer/copy-and-cut-text
    #[test]
    fn cut_of_an_empty_selection_on_the_first_line() {
        let mut d = doc_with("ab\ncd", Eol::Lf, &[cur(0, 1)]);
        d.cut();
        assert_eq!(d.text(), "cd");
        assert_eq!(cursors(&d), [p(0, 0)]);
        d.undo();
        assert_eq!(d.text(), "ab\ncd");
    }

    // spec: text-buffer/copy-and-cut-text
    #[test]
    fn cut_variants() {
        // Non-empty selection.
        let mut d = doc_with("abcd", Eol::Lf, &[Selection::new(p(0, 1), p(0, 3))]);
        assert_eq!(d.cut().text, "bc");
        assert_eq!(d.text(), "ad");
        // Single line buffer: the content goes, the line stays.
        let mut d = doc_with("abc", Eol::Lf, &[cur(0, 1)]);
        d.cut();
        assert_eq!(d.text(), "");
        // Cursors on the last two lines: the second one must not cut the first's line break.
        let mut d = doc_with("a\nb\nc", Eol::Lf, &[cur(1, 0), cur(2, 0)]);
        d.cut();
        assert_eq!(d.text(), "a\n");
        // CRLF buffer, middle line.
        let mut d = doc_with("a\nb\nc", Eol::CrLf, &[cur(1, 0)]);
        assert_eq!(d.cut().text, "b\r\n");
        assert_eq!(d.text(), "a\r\nc");
    }

    // spec: text-buffer/copy-and-cut-text
    #[test]
    fn cut_is_its_own_undo_group() {
        let mut d = Document::from_text("", Eol::Lf);
        d.type_text("a");
        d.type_text("b");
        d.set_selections(&[Selection::new(p(0, 0), p(0, 1))], 0);
        d.cut();
        d.type_text("x");
        assert_eq!(d.text(), "xb");
        d.undo();
        assert_eq!(d.text(), "b");
        d.undo();
        assert_eq!(d.text(), "ab");
        d.undo();
        assert_eq!(d.text(), "");
    }

    // spec: text-buffer/paste-distribution
    #[test]
    fn whole_line_paste_goes_above_the_current_line() {
        let mut d = doc_with("xy", Eol::Lf, &[cur(0, 1)]);
        d.paste(&from_empty("ab\n"));
        assert_eq!(d.text(), "ab\nxy");
        assert_eq!(cursors(&d), [p(1, 1)]);
        d.undo();
        assert_eq!(d.text(), "xy");
        assert_eq!(cursors(&d), [p(0, 1)]);
    }

    // spec: text-buffer/paste-distribution
    #[test]
    fn lines_are_spread_across_cursors() {
        let mut d = doc_with("a\nb\nc", Eol::Lf, &[cur(0, 1), cur(1, 1), cur(2, 1)]);
        d.paste(&ClipboardData::plain("1\n2\n3\n"));
        assert_eq!(d.text(), "a1\nb2\nc3");
        assert_eq!(cursors(&d), [p(0, 2), p(1, 2), p(2, 2)]);
    }

    // spec: text-buffer/paste-distribution
    #[test]
    fn mismatched_line_count_pastes_everywhere() {
        let mut d = doc_with("a\nb\nc", Eol::Lf, &[cur(0, 1), cur(1, 1), cur(2, 1)]);
        d.paste(&ClipboardData::plain("1\n2"));
        assert_eq!(d.text(), "a1\n2\nb1\n2\nc1\n2");
    }

    // spec: text-buffer/paste-distribution
    #[test]
    fn crlf_clipboard_into_an_lf_buffer() {
        let mut d = Document::from_text("", Eol::Lf);
        d.paste(&ClipboardData::plain("x\r\ny"));
        assert_eq!(d.text(), "x\ny");
        let mut d = Document::from_text("", Eol::CrLf);
        d.paste(&ClipboardData::plain("x\ny\rz"));
        assert_eq!(d.text(), "x\r\ny\r\nz");
    }

    // spec: text-buffer/paste-distribution
    #[test]
    fn multicursor_text_is_distributed_when_counts_match() {
        // VS Code cursor.test.ts 'issue #4996: Multiple cursor paste pastes contents of all
        // cursors'.
        let mut d = doc_with("line1\nline2\nline3", Eol::Lf, &[cur(0, 0), cur(1, 0)]);
        let data = ClipboardData {
            text: "a\nb\nc\nd".to_owned(),
            multicursor_text: Some(vec!["a\nb".to_owned(), "c\nd".to_owned()]),
            from_empty_selection: false,
        };
        d.paste(&data);
        assert_eq!(d.text(), "a\nbline1\nc\ndline2\nline3");
    }

    // spec: text-buffer/paste-distribution
    #[test]
    fn multicursor_text_from_empty_selections_paste_above_each_line() {
        // VS Code cursor.test.ts 'issue #256039' (result is the same under `spread`).
        let mut d = doc_with("line1\nline2\nline3", Eol::Lf, &[cur(0, 0), cur(1, 0)]);
        let data = ClipboardData {
            text: "line1\nline2\n".to_owned(),
            multicursor_text: Some(vec!["line1\n".to_owned(), "line2\n".to_owned()]),
            from_empty_selection: true,
        };
        d.paste(&data);
        assert_eq!(d.text(), "line1\nline1\nline2\nline2\nline3");
    }

    // VS Code cursor.test.ts multiCursorPasteCases (issues #16155, #43722, #46440), labelled.
    // spec: text-buffer/paste-distribution
    #[test]
    fn vscode_multi_cursor_paste_cases() {
        let sel4 = |n: u32| -> Vec<Selection> {
            (0..n).map(|l| Selection::new(p(l, 0), p(l, 4))).collect()
        };
        let cases: Vec<(&str, Vec<Selection>, &str, &str)> = vec![
            (
                "test\ntest\ntest\ntest",
                sel4(4),
                "aaa\nbbb\nccc\n",
                "aaa\nbbb\nccc\n\naaa\nbbb\nccc\n\naaa\nbbb\nccc\n\naaa\nbbb\nccc\n",
            ),
            (
                "test\ntest\ntest\ntest",
                sel4(4),
                "aaa\r\nbbb\r\nccc\r\nddd\r\n",
                "aaa\nbbb\nccc\nddd",
            ),
            (
                "line1\nline2\nline3",
                vec![cur(0, 0), cur(1, 0), cur(2, 0)],
                "a\nb\nc",
                "aline1\nbline2\ncline3",
            ),
            (
                "line1\nline2\nline3",
                vec![cur(0, 0), cur(1, 0), cur(2, 0)],
                "a\nb\nc\n",
                "aline1\nbline2\ncline3",
            ),
        ];
        for (text, sels, pasted, expected) in cases {
            let mut d = doc_with(text, Eol::Lf, &sels);
            d.paste(&ClipboardData::plain(pasted));
            assert_eq!(d.text(), expected, "pasting {pasted:?}");
        }
    }

    // VS Code cursor.test.ts 'issue #85712' (paste line moves cursor to the next line).
    // spec: text-buffer/paste-distribution
    #[test]
    fn vscode_issue_85712_paste_line_cursor() {
        let mut d = doc_with("abc123\n", Eol::Lf, &[cur(1, 0)]);
        d.paste(&from_empty("something\n"));
        assert_eq!(d.text(), "abc123\nsomething\n");
        assert_eq!(cursors(&d), [p(2, 0)]);
    }

    // VS Code cursor.test.ts 'simple paste' / 'multi-line selection paste' / 'paste multi-line
    // text'.
    // spec: text-buffer/paste-distribution
    #[test]
    fn vscode_simple_pastes() {
        let mut d = doc_with("123456789\n123456789", Eol::Lf, &[cur(0, 4)]);
        d.paste(&ClipboardData::plain("cc"));
        assert_eq!(d.text(), "1234cc56789\n123456789");
        let mut d = doc_with(
            "123456789\n123456789",
            Eol::Lf,
            &[Selection::new(p(0, 4), p(1, 2))],
        );
        d.paste(&ClipboardData::plain("cc"));
        assert_eq!(d.text(), "1234cc3456789");
        let mut d = doc_with("123456789\n123456789", Eol::Lf, &[cur(0, 4)]);
        d.paste(&ClipboardData::plain("aaaaaaa\nbbbbbbb"));
        assert_eq!(d.text(), "1234aaaaaaa\nbbbbbbb56789\n123456789");
    }

    // spec: text-buffer/paste-distribution
    #[test]
    fn paste_is_its_own_undo_group() {
        let mut d = Document::from_text("", Eol::Lf);
        d.type_text("a");
        d.paste(&ClipboardData::plain("PP"));
        d.type_text("b");
        assert_eq!(d.text(), "aPPb");
        d.undo();
        assert_eq!(d.text(), "aPP");
        d.undo();
        assert_eq!(d.text(), "a");
        d.undo();
        assert_eq!(d.text(), "");
    }

    #[test]
    fn paste_on_new_line_needs_empty_selection_and_trailing_line_break_only() {
        // A selection: replaced by the text.
        let mut d = doc_with("xy", Eol::Lf, &[Selection::new(p(0, 0), p(0, 1))]);
        d.paste(&from_empty("ab\n"));
        assert_eq!(d.text(), "ab\ny");
        // Line break not only at the end: pasted at the cursor.
        let mut d = doc_with("xy", Eol::Lf, &[cur(0, 1)]);
        d.paste(&from_empty("a\nb\n"));
        assert_eq!(d.text(), "xa\nb\ny");
        // CRLF clipboard text counts as a line break at the end.
        let mut d = doc_with("xy", Eol::Lf, &[cur(0, 1)]);
        d.paste(&from_empty("ab\r\n"));
        assert_eq!(d.text(), "ab\nxy");
        assert_eq!(cursors(&d), [p(1, 1)]);
    }

    // spec: text-buffer/paste-distribution
    #[test]
    fn several_whole_line_pastes_on_one_line_keep_each_cursor_on_it() {
        let mut d = doc_with("xyz\nq", Eol::Lf, &[cur(0, 1), cur(0, 2)]);
        d.paste(&from_empty("ab\n"));
        assert_eq!(d.text(), "ab\nab\nxyz\nq");
        assert_eq!(cursors(&d), [p(2, 1), p(2, 2)]);
    }

    #[test]
    fn split_lines_handles_all_breaks() {
        assert_eq!(split_lines("a\r\nb\rc\nd"), ["a", "b", "c", "d"]);
        assert_eq!(split_lines(""), [""]);
        assert_eq!(split_lines("a\n"), ["a", ""]);
    }
}
