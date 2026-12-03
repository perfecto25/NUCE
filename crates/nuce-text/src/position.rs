//! Positions, ranges and selections. Columns are UTF-8 byte offsets within the line content.

/// A position: 0-based line and UTF-8 byte column within the line content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

impl Position {
    #[must_use]
    pub const fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }
}

/// A half-open range `[start, end)`. `start <= end` is expected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

impl Range {
    #[must_use]
    pub const fn new(start: Position, end: Position) -> Self {
        Self { start, end }
    }

    /// Builds a range from two positions in either order.
    #[must_use]
    pub fn ordered(a: Position, b: Position) -> Self {
        if a <= b {
            Self::new(a, b)
        } else {
            Self::new(b, a)
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// A selection with an anchor and an active (caret) end; either may come first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Selection {
    pub anchor: Position,
    pub active: Position,
}

impl Selection {
    #[must_use]
    pub const fn new(anchor: Position, active: Position) -> Self {
        Self { anchor, active }
    }

    /// An empty selection (cursor).
    #[must_use]
    pub const fn cursor(at: Position) -> Self {
        Self::new(at, at)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.anchor == self.active
    }

    #[must_use]
    pub fn is_reversed(&self) -> bool {
        self.active < self.anchor
    }

    #[must_use]
    pub fn start(&self) -> Position {
        self.anchor.min(self.active)
    }

    #[must_use]
    pub fn end(&self) -> Position {
        self.anchor.max(self.active)
    }

    #[must_use]
    pub fn range(&self) -> Range {
        Range::ordered(self.anchor, self.active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_orders_by_line_then_column() {
        assert!(Position::new(0, 9) < Position::new(1, 0));
        assert!(Position::new(1, 1) < Position::new(1, 2));
    }

    #[test]
    fn selection_helpers() {
        let s = Selection::new(Position::new(1, 3), Position::new(0, 2));
        assert!(s.is_reversed());
        assert!(!s.is_empty());
        assert_eq!(s.start(), Position::new(0, 2));
        assert_eq!(s.end(), Position::new(1, 3));
        assert_eq!(s.range(), Range::new(s.start(), s.end()));
        assert!(Selection::cursor(Position::new(0, 0)).is_empty());
        assert!(Range::default().is_empty());
    }
}
