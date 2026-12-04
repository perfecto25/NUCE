//! Go to Line input parsing.
//!
//! Port of the line/column branch of VS Code `AbstractGotoLineQuickAccessProvider.parsePosition`
//! (`gotoLineQuickAccess.ts`); the `::offset` branch is not implemented. MIT, Microsoft
//! Corporation.

use crate::columns::{column_from_visible_column, visible_column_from_column};
use nuce_text::{Position, TextBuffer};

/// JavaScript `parseInt(s.trim(), 10)`: a leading integer, or `None` for NaN.
fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, rest) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let digits: &str = &rest[..rest.bytes().take_while(u8::is_ascii_digit).count()];
    if digits.is_empty() {
        return None;
    }
    let n = digits.parse::<i64>().unwrap_or(i64::MAX);
    Some(if neg { -n } else { n })
}

/// Parses `line[,:#]column` (1-based; negatives count from the end; column is a visible
/// column) to a model position, or `None` when the line part is not an integer (or the text
/// starts with `:`, the unsupported offset syntax).
#[must_use]
pub fn parse_position(buf: &TextBuffer, text: &str, tab_size: u32) -> Option<Position> {
    if text.starts_with(':') {
        return None;
    }
    let mut parts = text.split([',', ':', '#']);
    let line_part = parts.next()?;
    let col_part = parts.next();
    let max_line = i64::from(buf.line_count());
    let mut line = parse_int(line_part)?;
    if line < 0 {
        line += max_line + 1;
    }
    line = line.clamp(1, max_line);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let line_index = (line - 1) as u32;
    let content = buf.line(line_index);
    let Some(mut column) = col_part.and_then(parse_int) else {
        return Some(Position::new(line_index, 0));
    };
    let max_column = i64::from(visible_column_from_column(
        &content,
        buf.line_len(line_index),
        tab_size,
    )) + 1;
    if column < 0 {
        column += max_column;
    }
    column = column.clamp(1, max_column);
    Some(Position::new(
        line_index,
        column_from_visible_column(&content, column - 1, tab_size),
    ))
}

/// The state of the interim Go to Line box. Painting reads it; the interaction (keys, preview
/// reveal, Enter, Escape) drives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GotoState {
    /// The box is shown.
    pub open: bool,
    /// The text typed so far.
    pub text: String,
    /// The position the text parses to; its line is highlighted with
    /// `editor.rangeHighlightBackground`.
    pub preview: Option<Position>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use nuce_text::Eol;

    fn ten_lines() -> TextBuffer {
        let mut t: Vec<String> = (0..9).map(|i| format!("line{i}")).collect();
        t.push("xyz".into());
        TextBuffer::from_text(&t.join("\n"), Eol::Lf)
    }

    // spec: editor-view/go-to-line
    #[test]
    fn line_and_column() {
        let buf = TextBuffer::from_text("a\nb\nabcdefgh", Eol::Lf);
        assert_eq!(parse_position(&buf, "3:5", 4), Some(Position::new(2, 4)));
    }

    // spec: editor-view/go-to-line
    #[test]
    fn other_separators_and_negatives() {
        let buf = ten_lines();
        assert_eq!(parse_position(&buf, "3,2", 4), Some(Position::new(2, 1)));
        assert_eq!(parse_position(&buf, "3#2", 4), Some(Position::new(2, 1)));
        assert_eq!(parse_position(&buf, "-1", 4), Some(Position::new(9, 0)));
        assert_eq!(parse_position(&buf, "5:-1", 4), Some(Position::new(4, 4)));
    }

    // spec: editor-view/go-to-line
    #[test]
    fn column_counts_visible_columns() {
        let buf = TextBuffer::from_text("\tab", Eol::Lf);
        assert_eq!(parse_position(&buf, "1:6", 4), Some(Position::new(0, 2)));
    }

    // spec: editor-view/go-to-line
    #[test]
    fn out_of_range_values_clamp() {
        let buf = ten_lines();
        assert_eq!(
            parse_position(&buf, "999:999", 4),
            Some(Position::new(9, 3))
        );
        assert_eq!(parse_position(&buf, "-999", 4), Some(Position::new(0, 0)));
    }

    // spec: editor-view/go-to-line
    #[test]
    fn non_integer_line_selects_nothing() {
        let buf = ten_lines();
        assert_eq!(parse_position(&buf, "", 4), None);
        assert_eq!(parse_position(&buf, "abc", 4), None);
        assert_eq!(parse_position(&buf, ":5", 4), None);
        assert_eq!(parse_position(&buf, "3:x", 4), Some(Position::new(2, 0)));
    }
}
