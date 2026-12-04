//! Line-level change records: which model lines an operation replaced.
//!
//! Views that cache per-line data (word wrap) need to know which lines changed. [`Document`]
//! records one [`LineEdit`] list per applied edit batch and hands the composed result out
//! through `Document::take_line_edits`.
//!
//! [`Document`]: crate::Document

use crate::buffer::TextBuffer;
use crate::position::Range;

/// `old_line_count` lines starting at `start_line` (before the change) became `new_line_count`
/// lines. In a list returned by `take_line_edits`, the entries are ascending and do not touch
/// the same line, and each `start_line` is in the coordinates after the earlier entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineEdit {
    pub start_line: u32,
    pub old_line_count: u32,
    pub new_line_count: u32,
}

/// Merges `next` into `prev` when they touch the same line (`next` starts at or before the last
/// line `prev` produced). Both are in the same coordinate convention (`next` after `prev`).
fn try_merge(prev: LineEdit, next: LineEdit) -> Option<LineEdit> {
    let prev_end = prev.start_line + prev.new_line_count;
    if next.start_line >= prev_end {
        return None;
    }
    // Merged region in the coordinates after `prev`.
    let region_end = prev_end.max(next.start_line + next.old_line_count);
    let tail = region_end - (next.start_line + next.old_line_count);
    Some(LineEdit {
        start_line: prev.start_line,
        old_line_count: prev.old_line_count + (region_end - prev_end),
        new_line_count: (next.start_line - prev.start_line) + next.new_line_count + tail,
    })
}

/// Line breaks in `text`: `\r\n`, `\r` and `\n` each count once.
fn count_breaks(text: &str) -> usize {
    let b = text.as_bytes();
    let mut n = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\r' => {
                n += 1;
                if b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            b'\n' => n += 1,
            _ => {}
        }
        i += 1;
    }
    n
}

/// The line edits of one `apply_edits` batch. `edits` are in pre-edit coordinates (any order).
pub(crate) fn batch_line_edits(buf: &TextBuffer, edits: &[(Range, String)]) -> Vec<LineEdit> {
    let mut items: Vec<(usize, Range, u32)> = edits
        .iter()
        .filter(|(r, t)| !(r.is_empty() && t.is_empty()))
        .map(|(r, t)| {
            let range =
                Range::ordered(buf.validate_position(r.start), buf.validate_position(r.end));
            let new_lines = u32::try_from(count_breaks(t)).unwrap_or(u32::MAX);
            (buf.offset_at(range.start), range, new_lines)
        })
        .collect();
    items.sort_by_key(|(start, range, _)| (*start, buf.offset_at(range.end)));
    let mut out: Vec<LineEdit> = Vec::with_capacity(items.len());
    // Lines added so far by earlier edits (new minus old), to shift later starts.
    let mut shift: i64 = 0;
    for (_, range, new_breaks) in items {
        let old = range.end.line - range.start.line + 1;
        let new = new_breaks + 1;
        let start = i64::from(range.start.line) + shift;
        let edit = LineEdit {
            start_line: u32::try_from(start.max(0)).unwrap_or(0),
            old_line_count: old,
            new_line_count: new,
        };
        shift += i64::from(new) - i64::from(old);
        match out.last().copied().and_then(|p| try_merge(p, edit)) {
            Some(m) => *out.last_mut().expect("non-empty") = m,
            None => out.push(edit),
        }
    }
    out
}

/// Accumulates the batches applied since the last `take`.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChangeLog {
    /// Line count before the first pending batch.
    n0: u32,
    /// Each batch with the document's line count after it.
    batches: Vec<(Vec<LineEdit>, u32)>,
}

impl ChangeLog {
    pub(crate) fn record(&mut self, before_lines: u32, after_lines: u32, edits: Vec<LineEdit>) {
        if edits.is_empty() {
            return;
        }
        if self.batches.is_empty() {
            self.n0 = before_lines;
        }
        self.batches.push((edits, after_lines));
    }

    /// The pending changes. One batch is returned as is; several are summarized by one change
    /// spanning everything between the first and last touched lines.
    pub(crate) fn take(&mut self, current_lines: u32) -> Vec<LineEdit> {
        let n0 = self.n0;
        let mut batches = std::mem::take(&mut self.batches);
        match batches.len() {
            0 => Vec::new(),
            1 => batches.pop().map(|(e, _)| e).unwrap_or_default(),
            _ => {
                let mut min_start = u32::MAX;
                let mut min_tail = u32::MAX;
                for (edits, after) in &batches {
                    let (Some(first), Some(last)) = (edits.first(), edits.last()) else {
                        continue;
                    };
                    min_start = min_start.min(first.start_line);
                    let end = last.start_line + last.new_line_count;
                    min_tail = min_tail.min(after.saturating_sub(end));
                }
                let limit = n0.min(current_lines);
                let start = min_start.min(limit);
                let tail = min_tail.min(limit - start);
                vec![LineEdit {
                    start_line: start,
                    old_line_count: n0 - start - tail,
                    new_line_count: current_lines - start - tail,
                }]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Eol;
    use crate::position::Position;

    fn p(l: u32, c: u32) -> Position {
        Position::new(l, c)
    }

    fn le(s: u32, o: u32, n: u32) -> LineEdit {
        LineEdit {
            start_line: s,
            old_line_count: o,
            new_line_count: n,
        }
    }

    #[test]
    fn counts_breaks() {
        assert_eq!(count_breaks("a\r\nb\rc\nd"), 3);
        assert_eq!(count_breaks(""), 0);
    }

    #[test]
    fn single_line_edit_is_one_for_one() {
        let b = TextBuffer::from_text("abc\ndef", Eol::Lf);
        let r = Range::new(p(1, 1), p(1, 2));
        assert_eq!(batch_line_edits(&b, &[(r, "x".into())]), [le(1, 1, 1)]);
    }

    #[test]
    fn multi_line_replace_counts_lines() {
        let b = TextBuffer::from_text("a\nb\nc\nd", Eol::Lf);
        let r = Range::new(p(1, 0), p(2, 1));
        assert_eq!(
            batch_line_edits(&b, &[(r, "x\ny\nz".into())]),
            [le(1, 2, 3)]
        );
        assert_eq!(batch_line_edits(&b, &[(r, String::new())]), [le(1, 2, 1)]);
    }

    #[test]
    fn later_edits_use_shifted_starts() {
        let b = TextBuffer::from_text("a\nb\nc\nd", Eol::Lf);
        let e1 = (Range::new(p(0, 1), p(0, 1)), "\n".to_owned());
        let e2 = (Range::new(p(2, 1), p(2, 1)), "\n".to_owned());
        assert_eq!(batch_line_edits(&b, &[e2, e1]), [le(0, 1, 2), le(3, 1, 2)]);
    }

    #[test]
    fn edits_on_the_same_line_merge() {
        let b = TextBuffer::from_text("abcdef\nx", Eol::Lf);
        let e1 = (Range::new(p(0, 1), p(0, 1)), "\n".to_owned());
        let e2 = (Range::new(p(0, 4), p(0, 4)), "\n".to_owned());
        // first: line 0 -> 2 lines; second touches the line the first ended on
        assert_eq!(batch_line_edits(&b, &[e1, e2]), [le(0, 1, 3)]);
    }

    #[test]
    fn merge_with_overlapping_old_region() {
        // prev turned 1 line into 2 (lines 0..2); next replaces lines 1..3 with 1 line.
        let m = try_merge(le(0, 1, 2), le(1, 2, 1)).unwrap();
        assert_eq!(m, le(0, 2, 2));
        assert_eq!(try_merge(le(0, 1, 2), le(2, 1, 1)), None);
    }

    #[test]
    fn several_batches_are_summarized() {
        let mut log = ChangeLog::default();
        log.record(10, 11, vec![le(3, 1, 2)]);
        log.record(11, 11, vec![le(7, 1, 1)]);
        // lines 0..3 untouched; the last 3 lines are untouched
        assert_eq!(log.take(11), [le(3, 4, 5)]);
        assert!(log.take(11).is_empty());
    }
}
