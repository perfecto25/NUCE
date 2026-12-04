//! View lines: the lines as displayed. With wrapping off (the only mode so far) view lines are
//! model lines; the trait lets wrapping plug in later without touching cursor code.

use nuce_text::{Position, TextBuffer};
use std::borrow::Cow;
use std::ops::Range;

/// A position in view space: a view line and a UTF-8 byte column within that view line's text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewPosition {
    pub line: u32,
    pub column: u32,
}

/// Which side of a wrap point a position at a break offset is shown on. A position exactly at a
/// break belongs to the end of the earlier view line (`Left`) or the start of the next (`Right`);
/// VS Code keeps this in the cursor's view state (`PositionAffinity`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Affinity {
    Left,
    #[default]
    Right,
}

/// Mapping between model lines and view lines.
pub trait ViewModel {
    fn view_line_count(&self, buf: &TextBuffer) -> u32;

    /// Text of a view line (without any wrapping indent).
    fn view_line<'a>(&self, buf: &'a TextBuffer, view_line: u32) -> Cow<'a, str>;

    /// The model line and the byte range of it shown by `view_line`.
    fn view_line_span(&self, buf: &TextBuffer, view_line: u32) -> (u32, Range<u32>);

    fn model_to_view(&self, buf: &TextBuffer, pos: Position) -> ViewPosition;

    fn view_to_model(&self, buf: &TextBuffer, pos: ViewPosition) -> Position;

    /// Like [`ViewModel::model_to_view`], but a position at a wrap point with
    /// [`Affinity::Left`] is placed at the end of the earlier view line.
    fn model_to_view_affinity(
        &self,
        buf: &TextBuffer,
        pos: Position,
        _affinity: Affinity,
    ) -> ViewPosition {
        self.model_to_view(buf, pos)
    }

    /// Whether `view_line` is the first view line of its model line. The model byte range
    /// returned by [`ViewModel::view_line_span`] always starts at 0 exactly for these.
    fn is_first_segment(&self, buf: &TextBuffer, view_line: u32) -> bool {
        self.view_line_span(buf, view_line).1.start == 0
    }

    /// The line-number label (1-based model line) of a view line: `None` for a wrapped
    /// continuation, which shows no number.
    fn line_number(&self, buf: &TextBuffer, view_line: u32) -> Option<u32> {
        let (model_line, span) = self.view_line_span(buf, view_line);
        (span.start == 0).then_some(model_line + 1)
    }

    /// Visible columns by which the text of `view_line` is indented when drawn: the
    /// `wrappingIndent` of wrapped continuations, 0 for first segments. Visual only; it is not
    /// part of [`ViewModel::view_line`] or of any column.
    fn view_line_indent(&self, _buf: &TextBuffer, _view_line: u32) -> u32 {
        0
    }
}

/// Wrapping off: view line `n` is model line `n`.
#[derive(Clone, Copy, Debug, Default)]
pub struct IdentityViewModel;

impl ViewModel for IdentityViewModel {
    fn view_line_count(&self, buf: &TextBuffer) -> u32 {
        buf.line_count()
    }

    fn view_line<'a>(&self, buf: &'a TextBuffer, view_line: u32) -> Cow<'a, str> {
        buf.line(view_line)
    }

    fn view_line_span(&self, buf: &TextBuffer, view_line: u32) -> (u32, Range<u32>) {
        (view_line, 0..buf.line_len(view_line))
    }

    fn model_to_view(&self, _buf: &TextBuffer, pos: Position) -> ViewPosition {
        ViewPosition {
            line: pos.line,
            column: pos.column,
        }
    }

    fn view_to_model(&self, buf: &TextBuffer, pos: ViewPosition) -> Position {
        buf.validate_position(Position::new(pos.line, pos.column))
    }
}

/// View lines intersecting the viewport: `[first, last_exclusive)`, clamped to `view_line_count`.
#[must_use]
pub fn visible_view_lines(
    scroll_top: f64,
    viewport_height: f64,
    line_height: f64,
    view_line_count: u32,
) -> Range<u32> {
    if line_height <= 0.0 || viewport_height <= 0.0 {
        return 0..0;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let first = ((scroll_top / line_height).floor().max(0.0) as u32).min(view_line_count);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let last = (((scroll_top + viewport_height) / line_height)
        .ceil()
        .max(0.0) as u32)
        .min(view_line_count);
    first..last.max(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nuce_text::Eol;

    #[test]
    fn identity_maps_lines() {
        let buf = TextBuffer::from_text("ab\ncde\nf", Eol::Lf);
        let vm = IdentityViewModel;
        assert_eq!(vm.view_line_count(&buf), 3);
        assert_eq!(vm.view_line(&buf, 1), "cde");
        assert_eq!(vm.view_line_span(&buf, 1), (1, 0..3));
        let v = vm.model_to_view(&buf, Position::new(1, 2));
        assert_eq!(v, ViewPosition { line: 1, column: 2 });
        assert_eq!(vm.view_to_model(&buf, v), Position::new(1, 2));
    }

    #[test]
    fn visible_range() {
        // 800px tall, line height 19, scrolled to line 500_000: 43 lines.
        let r = visible_view_lines(500_000.0 * 19.0, 800.0, 19.0, 1_000_000);
        assert_eq!(r, 500_000..500_043);
        assert_eq!(visible_view_lines(0.0, 100.0, 19.0, 3), 0..3);
        assert_eq!(visible_view_lines(10.0, 20.0, 19.0, 100), 0..2);
    }
}
