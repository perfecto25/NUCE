//! `TextBuffer`: rope storage, line/position API, VS Code position conversion and atomic edits.
//!
//! The buffer holds a single normalized EOL. For CRLF buffers each line ends with `\r\n` and the
//! line API strips it.

use std::borrow::Cow;
use std::fmt;

use ropey::Rope;

use crate::codec::{self, Encoding, Eol};
use crate::position::{Position, Range};

/// A VS Code extension-API position: 0-based line, character in UTF-16 code units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VsPosition {
    pub line: u32,
    pub character: u32,
}

/// Error from [`TextBuffer::apply_edits`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// Two edit ranges overlap.
    Overlap { first: Range, second: Range },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Overlap { first, second } => {
                write!(f, "overlapping edit ranges {first:?} and {second:?}")
            }
        }
    }
}

impl std::error::Error for EditError {}

fn cow_into_owned_option(cow: Cow<'_, str>) -> Option<String> {
    match cow {
        Cow::Borrowed(_) => None,
        Cow::Owned(s) => Some(s),
    }
}

/// A cheap, immutable copy of a buffer's text with its encoding and EOL, for saving.
#[derive(Clone, Debug)]
pub struct BufferSnapshot {
    rope: Rope,
    eol: Eol,
    encoding: Encoding,
}

impl BufferSnapshot {
    #[must_use]
    pub fn eol(&self) -> Eol {
        self.eol
    }

    #[must_use]
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Text length in UTF-8 bytes (not the encoded file size).
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Writes the BOM (if the encoding has one) and the text, encoded chunk by chunk.
    pub fn write_to<W: std::io::Write>(&self, out: &mut W) -> std::io::Result<()> {
        out.write_all(self.encoding.bom())?;
        let mut scratch = Vec::new();
        for chunk in self.rope.chunks() {
            if matches!(self.encoding, Encoding::Utf8 | Encoding::Utf8Bom) {
                out.write_all(chunk.as_bytes())?;
            } else {
                scratch.clear();
                codec::append_encoded(chunk, self.encoding, &mut scratch);
                out.write_all(&scratch)?;
            }
        }
        Ok(())
    }
}

/// A rope-backed text buffer with a single normalized EOL.
#[derive(Clone, Debug)]
pub struct TextBuffer {
    rope: Rope,
    eol: Eol,
    encoding: Encoding,
    lossy: bool,
}

impl TextBuffer {
    /// Builds a buffer from text, normalizing every line break to `eol`.
    #[must_use]
    pub fn from_text(text: &str, eol: Eol) -> Self {
        let text = codec::normalize_eol(text, eol);
        Self {
            rope: Rope::from_str(&text),
            eol,
            encoding: Encoding::Utf8,
            lossy: false,
        }
    }

    /// Decodes file bytes, chooses the EOL (using `default_eol` when there are no line breaks)
    /// and normalizes the text.
    #[must_use]
    pub fn from_bytes(bytes: &[u8], default_eol: Eol) -> Self {
        let decoded = codec::decode(bytes);
        let (eol, text) = codec::detect_and_normalize(&decoded.text, default_eol);
        Self {
            rope: Rope::from_str(&text),
            eol,
            encoding: decoded.encoding,
            lossy: decoded.lossy,
        }
    }

    /// Like [`Self::from_bytes`] but takes ownership, so valid UTF-8 (with or without BOM) is
    /// decoded without copying; temporaries are dropped before returning.
    #[must_use]
    pub fn from_vec(bytes: Vec<u8>, default_eol: Eol) -> Self {
        let codec::Decoded {
            text,
            encoding,
            lossy,
        } = codec::decode_vec(bytes);
        let (eol, rewritten) = {
            let (eol, cow) = codec::detect_and_normalize(&text, default_eol);
            (eol, cow_into_owned_option(cow))
        };
        // When the text was rewritten, free the original before building the rope.
        let rope = if let Some(normalized) = rewritten {
            drop(text);
            Rope::from_str(&normalized)
        } else {
            Rope::from_str(&text)
        };
        Self {
            rope,
            eol,
            encoding,
            lossy,
        }
    }

    /// An O(1) snapshot (shared rope chunks) for background saving.
    #[must_use]
    pub fn snapshot(&self) -> BufferSnapshot {
        BufferSnapshot {
            rope: self.rope.clone(),
            eol: self.eol,
            encoding: self.encoding,
        }
    }

    #[must_use]
    pub fn with_encoding(mut self, encoding: Encoding) -> Self {
        self.encoding = encoding;
        self
    }

    #[must_use]
    pub fn eol(&self) -> Eol {
        self.eol
    }

    #[must_use]
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// True when decoding replaced invalid data with U+FFFD.
    #[must_use]
    pub fn is_lossy(&self) -> bool {
        self.lossy
    }

    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Text length in UTF-16 code units, line breaks included (CRLF counts 2, an astral
    /// character 2). O(1): the rope caches it.
    #[must_use]
    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    /// Number of lines; at least 1, and a trailing line break yields an empty last line.
    #[must_use]
    pub fn line_count(&self) -> u32 {
        u32::try_from(self.rope.len_lines()).unwrap_or(u32::MAX)
    }

    fn eol_len(&self) -> usize {
        self.eol.as_str().len()
    }

    fn last_line(&self) -> u32 {
        self.line_count() - 1
    }

    /// Byte length of line content (without EOL). The line must exist.
    fn line_content_len(&self, line: u32) -> usize {
        let l = line as usize;
        let start = self.rope.line_to_byte(l);
        let end = if l + 1 < self.rope.len_lines() {
            self.rope.line_to_byte(l + 1) - self.eol_len()
        } else {
            self.rope.len_bytes()
        };
        end - start
    }

    /// Content of `line` without its EOL; empty for a line past the end.
    #[must_use]
    pub fn line(&self, line: u32) -> Cow<'_, str> {
        if line > self.last_line() {
            return Cow::Borrowed("");
        }
        let l = line as usize;
        let start = self.rope.line_to_byte(l);
        let end = start + self.line_content_len(line);
        Cow::from(self.rope.byte_slice(start..end))
    }

    /// At most the first `max_chars` characters of `line` (without its EOL), without
    /// materializing the rest of the line.
    #[must_use]
    pub fn line_head(&self, line: u32, max_chars: usize) -> String {
        if line > self.last_line() {
            return String::new();
        }
        let start = self.rope.line_to_byte(line as usize);
        let end = start + self.line_content_len(line);
        self.rope
            .byte_slice(start..end)
            .chars()
            .take(max_chars)
            .collect()
    }

    /// The visible width of `line`'s leading whitespace (a tab advances to the next multiple of
    /// `tab_size`), or `None` when the line is empty or only whitespace. Walks the rope's
    /// characters and stops at the first non-whitespace one: O(indent), no allocation.
    #[must_use]
    pub fn leading_whitespace_width(&self, line: u32, tab_size: u32) -> Option<u32> {
        if line > self.last_line() {
            return None;
        }
        let tab = tab_size.max(1);
        let start = self.rope.line_to_byte(line as usize);
        let end = start + self.line_content_len(line);
        let mut indent = 0u32;
        for c in self.rope.byte_slice(start..end).chars() {
            match c {
                ' ' => indent += 1,
                '\t' => indent = indent - indent % tab + tab,
                _ => return Some(indent),
            }
        }
        None
    }

    /// Byte length of `line`'s content (0 past the end).
    #[must_use]
    pub fn line_len(&self, line: u32) -> u32 {
        if line > self.last_line() {
            0
        } else {
            u32::try_from(self.line_content_len(line)).unwrap_or(u32::MAX)
        }
    }

    /// Clamps like VS Code's `TextModel.validatePosition`: line to the last line, column to the
    /// line length, and a column inside a multi-byte character back to that character's start.
    #[must_use]
    pub fn validate_position(&self, pos: Position) -> Position {
        // Like VS Code, a line past the end clamps to the end of the last line.
        let line = pos.line.min(self.last_line());
        let len = self.line_content_len(line);
        let mut col = if pos.line > line {
            len
        } else {
            (pos.column as usize).min(len)
        };
        if col < len {
            let abs = self.rope.line_to_byte(line as usize) + col;
            let ch = self.rope.byte_to_char(abs);
            col = self.rope.char_to_byte(ch) - self.rope.line_to_byte(line as usize);
        }
        Position::new(line, u32::try_from(col).unwrap_or(u32::MAX))
    }

    #[must_use]
    pub fn validate_range(&self, range: Range) -> Range {
        Range::new(
            self.validate_position(range.start),
            self.validate_position(range.end),
        )
    }

    /// Absolute byte offset of a position (validated first).
    #[must_use]
    pub fn offset_at(&self, pos: Position) -> usize {
        let p = self.validate_position(pos);
        self.rope.line_to_byte(p.line as usize) + p.column as usize
    }

    /// Position of an absolute byte offset (clamped to the text end).
    #[must_use]
    pub fn position_at(&self, offset: usize) -> Position {
        let off = offset.min(self.rope.len_bytes());
        let off = self.rope.char_to_byte(self.rope.byte_to_char(off));
        let line = self.rope.byte_to_line(off);
        let line = u32::try_from(line).unwrap_or(u32::MAX);
        let col = (off - self.rope.line_to_byte(line as usize)).min(self.line_content_len(line));
        Position::new(line, u32::try_from(col).unwrap_or(u32::MAX))
    }

    /// The whole text, with the buffer EOL.
    #[must_use]
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Text in `range` (validated), with the buffer EOL.
    #[must_use]
    pub fn text_in_range(&self, range: Range) -> String {
        let r = self.validate_range(range);
        let (s, e) = (self.offset_at(r.start), self.offset_at(r.end));
        if e <= s {
            String::new()
        } else {
            self.rope.byte_slice(s..e).to_string()
        }
    }

    /// Encodes the full text with the buffer's encoding (BOM included).
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::encode(&self.text(), self.encoding)
    }

    /// Rewrites every line break to `eol`. Positions stay valid because columns exclude the EOL.
    pub fn set_eol(&mut self, eol: Eol) {
        if eol == self.eol {
            return;
        }
        let old_len = self.eol_len();
        let mut builder = ropey::RopeBuilder::new();
        let lines = self.rope.len_lines();
        for l in 0..lines {
            let start = self.rope.line_to_byte(l);
            let end = if l + 1 < lines {
                self.rope.line_to_byte(l + 1) - old_len
            } else {
                self.rope.len_bytes()
            };
            for chunk in self.rope.byte_slice(start..end).chunks() {
                builder.append(chunk);
            }
            if l + 1 < lines {
                builder.append(eol.as_str());
            }
        }
        self.rope = builder.finish();
        self.eol = eol;
    }

    /// Converts to a VS Code (UTF-16) position. The position is validated first.
    #[must_use]
    pub fn to_vscode(&self, pos: Position) -> VsPosition {
        let p = self.validate_position(pos);
        let line = self.line(p.line);
        let units: usize = line[..p.column as usize].chars().map(char::len_utf16).sum();
        VsPosition {
            line: p.line,
            character: u32::try_from(units).unwrap_or(u32::MAX),
        }
    }

    /// Converts from a VS Code position. A line past the end clamps to the end of the last
    /// line, a character past the line end to the line end, and a character inside a surrogate
    /// pair to the start of that character.
    #[must_use]
    pub fn from_vscode(&self, pos: VsPosition) -> Position {
        let line_no = pos.line.min(self.last_line());
        let line = self.line(line_no);
        if pos.line > line_no {
            return Position::new(line_no, u32::try_from(line.len()).unwrap_or(u32::MAX));
        }
        let target = pos.character as usize;
        let mut units = 0usize;
        let mut col = line.len();
        for (byte, ch) in line.char_indices() {
            let next = units + ch.len_utf16();
            if next > target || units == target {
                col = byte;
                break;
            }
            units = next;
        }
        Position::new(line_no, u32::try_from(col).unwrap_or(u32::MAX))
    }

    /// Atomically replaces several ranges (all in pre-edit coordinates). Ranges are validated and
    /// must not overlap (touching is fine). Edits are applied last-to-first. Returns the inverse
    /// edits, in ascending order, expressed in post-edit coordinates; applying them restores the
    /// previous text. Line breaks in the replacement text are normalized to the buffer EOL, and
    /// the inverse edits reflect the normalized lengths.
    pub fn apply_edits(
        &mut self,
        edits: &[(Range, String)],
    ) -> Result<Vec<(Range, String)>, EditError> {
        struct Item<'a> {
            start: usize,
            end: usize,
            text: Cow<'a, str>,
            range: Range,
        }
        let mut items: Vec<Item<'_>> = edits
            .iter()
            .map(|(r, t)| {
                let range = Range::ordered(
                    self.validate_position(r.start),
                    self.validate_position(r.end),
                );
                Item {
                    start: self.offset_at(range.start),
                    end: self.offset_at(range.end),
                    text: codec::normalize_eol(t, self.eol),
                    range,
                }
            })
            .collect();
        items.sort_by_key(|i| (i.start, i.end));
        for w in items.windows(2) {
            if w[1].start < w[0].end {
                return Err(EditError::Overlap {
                    first: w[0].range,
                    second: w[1].range,
                });
            }
        }

        // Old text and post-edit offsets, before mutating.
        let mut delta: isize = 0;
        let mut plan = Vec::with_capacity(items.len());
        for i in &items {
            let old = self.rope.byte_slice(i.start..i.end).to_string();
            let new_start = i.start.saturating_add_signed(delta);
            plan.push((new_start, new_start + i.text.len(), old));
            delta += i.text.len().cast_signed() - (i.end - i.start).cast_signed();
        }

        for i in items.iter().rev() {
            let cs = self.rope.byte_to_char(i.start);
            let ce = self.rope.byte_to_char(i.end);
            if ce > cs {
                self.rope.remove(cs..ce);
            }
            if !i.text.is_empty() {
                self.rope.insert(cs, &i.text);
            }
        }

        Ok(plan
            .into_iter()
            .map(|(s, e, old)| (Range::new(self.position_at(s), self.position_at(e)), old))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(s: &str) -> TextBuffer {
        TextBuffer::from_text(s, Eol::Lf)
    }

    fn p(l: u32, c: u32) -> Position {
        Position::new(l, c)
    }

    #[test]
    fn line_head_out_of_range_is_empty() {
        assert_eq!(buf("ab\ncd").line_head(2, 10), "");
        assert_eq!(buf("").line_head(5, 10), "");
    }

    #[test]
    fn line_head_caps_on_chars() {
        let b = buf("éé😀é\nx");
        assert_eq!(b.line_head(0, 3), "éé😀");
        assert_eq!(b.line_head(0, 100), "éé😀é");
        assert_eq!(b.line_head(0, 0), "");
    }

    #[test]
    fn line_head_excludes_eol() {
        let lf = buf("ab\ncd");
        assert_eq!(lf.line_head(0, 10), "ab");
        let crlf = TextBuffer::from_text("ab\r\ncd", Eol::CrLf);
        assert_eq!(crlf.line_head(0, 10), "ab");
        assert_eq!(crlf.line_head(1, 10), "cd");
    }

    #[test]
    fn len_utf16_counts_code_units() {
        assert_eq!(buf("").len_utf16(), 0);
        assert_eq!(buf("ab\ncd").len_utf16(), 5);
        assert_eq!(buf("é").len_utf16(), 1);
        assert_eq!(buf("a😀").len_utf16(), 3);
        let crlf = TextBuffer::from_text("a\nb", Eol::CrLf);
        assert_eq!(crlf.len_utf16(), 4);
    }

    // spec: text-buffer/line-and-position-addressing
    #[test]
    fn line_count_includes_empty_last_line() {
        let b = buf("a\nb\n");
        assert_eq!(b.line_count(), 3);
        assert_eq!(b.line(2), "");
        assert_eq!(b.line(0), "a");
    }

    // spec: text-buffer/line-and-position-addressing
    #[test]
    fn empty_buffer_has_one_line() {
        let b = buf("");
        assert_eq!(b.line_count(), 1);
        assert_eq!(b.line(0), "");
    }

    // spec: text-buffer/line-and-position-addressing
    #[test]
    fn out_of_range_positions_are_clamped() {
        let b = buf("éx\nyz");
        assert_eq!(b.validate_position(p(9, 0)), p(1, 2));
        assert_eq!(b.validate_position(p(0, 9)), p(0, 3));
        assert_eq!(b.validate_position(p(0, 1)), p(0, 0));
    }

    // spec: text-buffer/line-ending-detection-and-normalization
    #[test]
    fn majority_crlf_buffer() {
        let b = TextBuffer::from_bytes(b"a\r\nb\r\nc\n", Eol::Lf);
        assert_eq!(b.eol(), Eol::CrLf);
        assert_eq!(b.line_count(), 4);
        assert_eq!(b.text(), "a\r\nb\r\nc\r\n");
        assert_eq!(b.line(0), "a");
        assert_eq!(b.line(2), "c");
        assert_eq!(b.line(3), "");
        assert_eq!(b.line_len(0), 1);
    }

    // spec: text-buffer/line-ending-detection-and-normalization
    #[test]
    fn tie_goes_to_lf() {
        let b = TextBuffer::from_bytes(b"a\r\nb\nc", Eol::CrLf);
        assert_eq!(b.eol(), Eol::Lf);
        assert_eq!(b.text(), "a\nb\nc");
    }

    // spec: text-buffer/line-ending-detection-and-normalization
    #[test]
    fn lone_cr_is_a_line_break() {
        let b = TextBuffer::from_bytes(b"a\rb", Eol::Lf);
        assert_eq!(b.eol(), Eol::CrLf);
        assert_eq!((b.line(0).as_ref(), b.line(1).as_ref()), ("a", "b"));
    }

    // spec: text-buffer/line-ending-detection-and-normalization
    #[test]
    fn no_line_breaks_uses_default_eol() {
        assert_eq!(TextBuffer::from_bytes(b"abc", Eol::CrLf).eol(), Eol::CrLf);
        assert_eq!(TextBuffer::from_bytes(b"abc", Eol::Lf).eol(), Eol::Lf);
    }

    // spec: text-buffer/file-decoding
    #[test]
    fn from_bytes_reports_encoding_and_lossy() {
        for enc in [Encoding::Utf8Bom, Encoding::Utf16Le, Encoding::Utf16Be] {
            let b = TextBuffer::from_bytes(&codec::encode("hi", enc), Eol::Lf);
            assert_eq!((b.text().as_str(), b.encoding()), ("hi", enc));
        }
        let b = TextBuffer::from_bytes("naïve".as_bytes(), Eol::Lf);
        assert_eq!(
            (b.text().as_str(), b.encoding(), b.is_lossy()),
            ("naïve", Encoding::Utf8, false)
        );
        let b = TextBuffer::from_bytes(&[0x61, 0xFF, 0x62], Eol::Lf);
        assert_eq!(b.text(), "a\u{FFFD}b");
        assert!(b.is_lossy());
    }

    // spec: text-buffer/vs-code-position-conversion
    #[test]
    fn non_bmp_conversion() {
        let b = buf("a😀b");
        let vs = b.to_vscode(p(0, 5));
        assert_eq!(
            vs,
            VsPosition {
                line: 0,
                character: 3
            }
        );
        assert_eq!(b.from_vscode(vs), p(0, 5));
        assert_eq!(
            b.from_vscode(VsPosition {
                line: 0,
                character: 4
            }),
            p(0, 6)
        );
        assert_eq!(
            b.from_vscode(VsPosition {
                line: 0,
                character: 99
            }),
            p(0, 6)
        );
    }

    // spec: text-buffer/vs-code-position-conversion
    #[test]
    fn character_inside_surrogate_pair() {
        let b = buf("a😀b");
        assert_eq!(
            b.from_vscode(VsPosition {
                line: 0,
                character: 2
            }),
            p(0, 1)
        );
        assert_eq!(
            b.from_vscode(VsPosition {
                line: 0,
                character: 1
            }),
            p(0, 1)
        );
    }

    // spec: text-buffer/vs-code-position-conversion
    #[test]
    fn vscode_positions_past_the_end_are_clamped() {
        let b = buf("a😀b\nxy");
        assert_eq!(
            b.from_vscode(VsPosition {
                line: 0,
                character: 99
            }),
            p(0, 6)
        );
        assert_eq!(
            b.from_vscode(VsPosition {
                line: 7,
                character: 0
            }),
            p(1, 2)
        );
    }

    #[test]
    fn position_at_snaps_to_char_start() {
        let b = buf("é");
        assert_eq!(b.position_at(1), p(0, 0));
        assert_eq!(b.position_at(2), p(0, 2));
    }

    #[test]
    fn inserted_line_breaks_are_normalized_to_buffer_eol() {
        for eol in [Eol::Lf, Eol::CrLf] {
            for ins in ["\n", "\r", "\r\n"] {
                let mut b = TextBuffer::from_text("a\nb", eol);
                let inv = b
                    .apply_edits(&[(Range::new(p(1, 0), p(1, 0)), ins.to_string())])
                    .unwrap();
                assert_eq!(b.text(), format!("a{e}{e}b", e = eol.as_str()));
                assert_eq!(b.line_count(), 3);
                assert_eq!(
                    (b.line(0).as_ref(), b.line(1).as_ref(), b.line(2).as_ref()),
                    ("a", "", "b")
                );
                assert_eq!(inv[0].0, Range::new(p(1, 0), p(2, 0)));
                b.apply_edits(&inv).unwrap();
                assert_eq!(b.text(), format!("a{}b", eol.as_str()));
            }
        }
    }

    #[test]
    fn set_eol_rewrites_line_breaks() {
        let mut b = buf("a\nb\n\nc");
        b.set_eol(Eol::CrLf);
        assert_eq!(b.text(), "a\r\nb\r\n\r\nc");
        assert_eq!(b.line(3), "c");
        b.set_eol(Eol::Lf);
        assert_eq!(b.text(), "a\nb\n\nc");
    }

    #[test]
    fn text_extraction() {
        let b = TextBuffer::from_text("ab\ncd\nef", Eol::CrLf);
        assert_eq!(
            b.text_in_range(Range::new(p(0, 1), p(2, 1))),
            "b\r\ncd\r\ne"
        );
        assert_eq!(b.text_in_range(Range::new(p(1, 1), p(1, 1))), "");
        assert_eq!(b.offset_at(p(1, 1)), 5);
        assert_eq!(b.position_at(5), p(1, 1));
    }

    #[test]
    fn apply_edits_multi_and_inverse() {
        let mut b = buf("ab\ncd\nef");
        let edits = vec![
            (Range::new(p(0, 1), p(0, 1)), "x".to_string()),
            (Range::new(p(1, 0), p(1, 2)), "YYY".to_string()),
            (Range::new(p(2, 1), p(2, 1)), "x".to_string()),
        ];
        let inv = b.apply_edits(&edits).unwrap();
        assert_eq!(b.text(), "axb\nYYY\nexf");
        assert_eq!(inv[1], (Range::new(p(1, 0), p(1, 3)), "cd".to_string()));
        b.apply_edits(&inv).unwrap();
        assert_eq!(b.text(), "ab\ncd\nef");
    }

    #[test]
    fn apply_edits_unordered_and_adjacent() {
        let mut b = buf("abcd");
        let inv = b
            .apply_edits(&[
                (Range::new(p(0, 2), p(0, 4)), "Z".to_string()),
                (Range::new(p(0, 0), p(0, 2)), "Y".to_string()),
            ])
            .unwrap();
        assert_eq!(b.text(), "YZ");
        b.apply_edits(&inv).unwrap();
        assert_eq!(b.text(), "abcd");
    }

    #[test]
    fn apply_edits_rejects_overlap() {
        let mut b = buf("abcd");
        let err = b
            .apply_edits(&[
                (Range::new(p(0, 0), p(0, 3)), String::new()),
                (Range::new(p(0, 2), p(0, 4)), String::new()),
            ])
            .unwrap_err();
        assert!(matches!(err, EditError::Overlap { .. }));
        assert_eq!(b.text(), "abcd");
    }

    #[test]
    fn apply_edits_across_lines_crlf() {
        let mut b = TextBuffer::from_text("a\nb\nc", Eol::CrLf);
        let inv = b
            .apply_edits(&[(Range::new(p(0, 1), p(2, 0)), String::new())])
            .unwrap();
        assert_eq!(b.text(), "ac");
        assert_eq!(inv[0].1, "\r\nb\r\n");
        b.apply_edits(&inv).unwrap();
        assert_eq!(b.text(), "a\r\nb\r\nc");
    }

    #[test]
    fn to_bytes_round_trip() {
        let bytes = codec::encode("a\r\nb\r\n", Encoding::Utf16Le);
        let b = TextBuffer::from_bytes(&bytes, Eol::Lf);
        assert_eq!(b.to_bytes(), bytes);
    }

    #[test]
    fn leading_whitespace_width_cases() {
        let b = buf("  a\n\tb\n \t c\n\n   \r\nx");
        assert_eq!(b.leading_whitespace_width(0, 4), Some(2));
        assert_eq!(b.leading_whitespace_width(1, 4), Some(4));
        assert_eq!(b.leading_whitespace_width(2, 4), Some(5));
        assert_eq!(b.leading_whitespace_width(3, 4), None);
        assert_eq!(b.leading_whitespace_width(4, 4), None);
        assert_eq!(b.leading_whitespace_width(5, 4), Some(0));
        assert_eq!(b.leading_whitespace_width(99, 4), None);
        let crlf = TextBuffer::from_text("  a\r\n\t\r\n", Eol::CrLf);
        assert_eq!(crlf.leading_whitespace_width(0, 4), Some(2));
        assert_eq!(crlf.leading_whitespace_width(1, 4), None);
    }
}
