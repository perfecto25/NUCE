// Ported from VS Code `src/vs/editor/common/tokens/contiguousTokensStore.ts`
// (`ContiguousTokensStore.acceptEdit`) (MIT, Copyright (c) Microsoft Corporation), at tag
// 1.149.0.

//! The UI thread's token store: one [`LineTokens`] box per document line.

use nuce_text::{Position, Range};

use super::line::{self, LineTokens};

/// One line's tokens and whether they come from the heuristic pass.
struct Slot {
    tokens: LineTokens,
    heuristic: bool,
}

/// Per-line tokens, kept in step with the document by [`TokenStore::accept_edit`].
pub(crate) struct TokenStore {
    lines: Vec<Slot>,
}

impl TokenStore {
    /// A store of `line_count` lines, none tokenized.
    #[must_use]
    pub(crate) fn new(line_count: u32) -> Self {
        let mut lines = Vec::with_capacity(line_count as usize);
        lines.resize_with(line_count as usize, || Slot {
            tokens: line::untokenized(),
            heuristic: false,
        });
        Self { lines }
    }

    #[must_use]
    pub(crate) fn len(&self) -> u32 {
        u32::try_from(self.lines.len()).unwrap_or(u32::MAX)
    }

    /// `(start byte, metadata)` pairs of `line` (empty if it has no tokens), and whether they
    /// are heuristic.
    #[must_use]
    pub(crate) fn get(&self, line: u32) -> (&[u32], bool) {
        self.lines.get(line as usize).map_or((&[][..], false), |s| {
            (line::tokens_of(&s.tokens), s.heuristic)
        })
    }

    /// Whether `line` has been tokenized (an empty line that was tokenized counts).
    #[must_use]
    pub(crate) fn has_tokens(&self, line: u32) -> bool {
        self.lines
            .get(line as usize)
            .is_some_and(|s| !line::is_untokenized(&s.tokens))
    }

    /// The stored form of `line` (with its sentinel), for tests.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn raw(&self, line: u32) -> &[u32] {
        self.lines.get(line as usize).map_or(&[][..], |s| &s.tokens)
    }

    /// Replaces the tokens of `line`. Returns false for a line past the end.
    pub(crate) fn set(&mut self, line: u32, tokens: LineTokens, heuristic: bool) -> bool {
        match self.lines.get_mut(line as usize) {
            Some(slot) => {
                slot.tokens = tokens;
                slot.heuristic = heuristic;
                true
            }
            None => false,
        }
    }

    /// Makes the store `line_count` lines long (a safety net for edits that were not reported).
    pub(crate) fn resize(&mut self, line_count: u32) {
        self.lines.resize_with(line_count as usize, || Slot {
            tokens: line::untokenized(),
            heuristic: false,
        });
    }

    /// Heap bytes held by the store (token arrays and the slot vector).
    #[must_use]
    pub(crate) fn heap_bytes(&self) -> usize {
        self.lines.capacity() * std::mem::size_of::<Slot>()
            + self
                .lines
                .iter()
                .map(|s| s.tokens.len() * std::mem::size_of::<u32>())
                .sum::<usize>()
    }

    /// `acceptEdit`: the text in `range` was replaced by text with `eol_count` line breaks
    /// whose first line is `first_line_len` bytes long. Tokens on unchanged text keep their
    /// metadata and inserted text takes the metadata of the token it lands in. Cost is
    /// proportional to the edited lines (plus one move of the line table when lines are
    /// added or removed).
    pub(crate) fn accept_edit(&mut self, range: Range, eol_count: u32, first_line_len: u32) {
        self.accept_delete_range(range);
        self.accept_insert_text(range.start, eol_count, first_line_len);
    }

    fn take(&mut self, line: usize) -> LineTokens {
        std::mem::replace(&mut self.lines[line].tokens, line::untokenized())
    }

    fn accept_delete_range(&mut self, range: Range) {
        let first = range.start.line as usize;
        if first >= self.lines.len() {
            return;
        }
        if range.start.line == range.end.line {
            if range.start.column == range.end.column {
                return;
            }
            let t = self.take(first);
            self.lines[first].tokens = line::delete(t, range.start.column, range.end.column);
            return;
        }

        let mut heuristic = self.lines[first].heuristic;
        let t = self.take(first);
        let mut first_tokens = line::delete_ending(t, range.start.column);

        let last = range.end.line as usize;
        let last_tokens = if last < self.lines.len() {
            heuristic |= self.lines[last].heuristic;
            let t = self.take(last);
            line::delete_beginning(t, range.end.column)
        } else {
            line::untokenized()
        };

        // Take the remaining text on the last line and append it to the first line.
        first_tokens = line::append(first_tokens, last_tokens);
        self.lines[first].tokens = first_tokens;
        self.lines[first].heuristic = heuristic;

        // Delete the middle lines (and the last one, whose tokens were merged).
        let from = first + 1;
        let to = (last + 1).min(self.lines.len());
        if from < to {
            self.lines.drain(from..to);
        }
    }

    fn accept_insert_text(&mut self, at: Position, eol_count: u32, first_line_len: u32) {
        if eol_count == 0 && first_line_len == 0 {
            return;
        }
        let idx = at.line as usize;
        if idx >= self.lines.len() {
            return;
        }
        if eol_count == 0 {
            let t = self.take(idx);
            self.lines[idx].tokens = line::insert(t, at.column, first_line_len);
            return;
        }
        let t = self.take(idx);
        let t = line::delete_ending(t, at.column);
        self.lines[idx].tokens = line::insert(t, at.column, first_line_len);
        let at = idx + 1;
        self.lines.splice(
            at..at,
            std::iter::repeat_with(|| Slot {
                tokens: line::untokenized(),
                heuristic: false,
            })
            .take(eol_count as usize),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(l: u32, c: u32) -> Position {
        Position::new(l, c)
    }

    fn tokenized(tokens: &[(u32, u32)], len: u32) -> LineTokens {
        let flat: Vec<u32> = tokens.iter().flat_map(|&(s, m)| [s, m]).collect();
        line::massage(&flat, len, 0)
    }

    fn store(lines: &[(&[(u32, u32)], u32)]) -> TokenStore {
        let mut s = TokenStore::new(u32::try_from(lines.len()).unwrap());
        for (i, (t, len)) in lines.iter().enumerate() {
            s.set(u32::try_from(i).unwrap(), tokenized(t, *len), false);
        }
        s
    }

    #[test]
    fn single_line_insert_and_delete() {
        let mut s = store(&[(&[(0, 1), (4, 2)], 8)]);
        s.accept_edit(Range::new(p(0, 6), p(0, 6)), 0, 3);
        assert_eq!(s.get(0).0, [0, 1, 4, 2]);
        assert_eq!(s.raw(0), [0, 1, 4, 2, 11, 0]);
        s.accept_edit(Range::new(p(0, 0), p(0, 4)), 0, 0);
        assert_eq!(s.raw(0), [0, 2, 7, 0]);
    }

    #[test]
    fn multi_line_delete_joins_the_lines() {
        let mut s = store(&[
            (&[(0, 1), (3, 2)], 6),
            (&[(0, 3)], 4),
            (&[(0, 4), (2, 5)], 5),
        ]);
        // Delete from (0,4) to (2,2): "ab" of line 0's second token remains, line 2's tail.
        s.accept_edit(Range::new(p(0, 4), p(2, 2)), 0, 0);
        assert_eq!(s.len(), 1);
        assert_eq!(s.raw(0), [0, 1, 3, 2, 4, 5, 7, 0]);
    }

    #[test]
    fn multi_line_insert_adds_untokenized_lines() {
        let mut s = store(&[(&[(0, 1)], 6), (&[(0, 2)], 3)]);
        s.accept_edit(Range::new(p(0, 2), p(0, 2)), 2, 5);
        assert_eq!(s.len(), 4);
        // the first line was cut at the insertion point and extended by the inserted text
        assert_eq!(s.raw(0), [0, 1, 7, 0]);
        assert!(!s.has_tokens(1));
        assert!(!s.has_tokens(2));
        assert_eq!(s.raw(3), [0, 2, 3, 0]);
    }

    #[test]
    fn heap_bytes_counts_the_arrays() {
        let s = store(&[(&[(0, 1)], 6)]);
        assert!(s.heap_bytes() >= 16);
    }
}
