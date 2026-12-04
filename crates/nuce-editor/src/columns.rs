//! Visible-column math: exact port of VS Code `CursorColumns` (`cursorColumns.ts`) with
//! `strings.isFullWidthCharacter` and `strings.isEmojiImprecise` (`strings.ts`). MIT, Microsoft
//! Corporation. Lines are walked by grapheme cluster; a tab advances to the next multiple of
//! `tab_size`; a cluster whose first code point is full-width or an (imprecise) emoji counts 2,
//! every other cluster 1. Columns here are 0-based visible columns and UTF-8 byte offsets.

use unicode_segmentation::UnicodeSegmentation;

/// VS Code `strings.isFullWidthCharacter`.
#[must_use]
pub fn is_full_width(c: char) -> bool {
    let u = u32::from(c);
    matches!(u, 0x2E80..=0xD7AF | 0xF900..=0xFAFF | 0xFF01..=0xFF5E | 0xFFE0..=0xFFE6)
}

/// VS Code `strings.isEmojiImprecise`.
#[must_use]
pub fn is_emoji_imprecise(c: char) -> bool {
    let x = u32::from(c);
    matches!(x,
        0x1F1E6..=0x1F1FF | 8986 | 8987 | 9200 | 9203 | 9728..=10175 | 11088 | 11093
        | 127_744..=128_591 | 128_640..=128_764 | 128_992..=129_008 | 129_280..=129_535
        | 129_648..=129_782)
}

/// Visible column after a cluster starting with `c` that begins at visible column `vis`.
#[must_use]
pub fn advance(c: char, vis: u32, tab_size: u32) -> u32 {
    let tab = tab_size.max(1);
    if c == '\t' {
        vis + tab - vis % tab
    } else if is_full_width(c) || is_emoji_imprecise(c) {
        vis + 2
    } else {
        vis + 1
    }
}

/// Visible column of the byte offset `byte_col` in `line`.
#[must_use]
pub fn visible_column_from_column(line: &str, byte_col: u32, tab_size: u32) -> u32 {
    let mut end = (byte_col as usize).min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    let mut vis = 0;
    for g in line[..end].graphemes(true) {
        if let Some(c) = g.chars().next() {
            vis = advance(c, vis, tab_size);
        }
    }
    vis
}

/// Byte offset (always a grapheme-cluster boundary) whose visible column is nearest to
/// `visible_column`; ties go to the boundary before. Past the end gives the line length.
#[must_use]
pub fn column_from_visible_column(line: &str, visible_column: i64, tab_size: u32) -> u32 {
    if visible_column <= 0 {
        return 0;
    }
    let mut before_vis: i64 = 0;
    let mut before_col = 0usize;
    for (i, g) in line.grapheme_indices(true) {
        let Some(c) = g.chars().next() else { continue };
        let after_vis = i64::from(advance(
            c,
            u32::try_from(before_vis).unwrap_or(u32::MAX),
            tab_size,
        ));
        let after_col = i + g.len();
        if after_vis >= visible_column {
            let before_delta = visible_column - before_vis;
            let after_delta = after_vis - visible_column;
            let col = if after_delta < before_delta {
                after_col
            } else {
                before_col
            };
            return u32::try_from(col).unwrap_or(u32::MAX);
        }
        before_vis = after_vis;
        before_col = after_col;
    }
    u32::try_from(line.len()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_and_full_width() {
        assert_eq!(visible_column_from_column("\tx", 1, 4), 4);
        assert_eq!(visible_column_from_column("a\tb", 2, 4), 4);
        assert_eq!(visible_column_from_column("ab\tc", 3, 4), 4);
        assert_eq!(visible_column_from_column("\u{4e2d}a", 3, 4), 2);
        // a combining mark does not add a column; emoji count 2
        assert_eq!(visible_column_from_column("e\u{301}x", 3, 4), 1);
        assert_eq!(visible_column_from_column("\u{1F600}a", 4, 4), 2);
        assert_eq!(visible_column_from_column("abc", 99, 4), 3);
    }

    #[test]
    fn column_from_visible() {
        assert_eq!(column_from_visible_column("abc", 2, 4), 2);
        assert_eq!(column_from_visible_column("abc", 10, 4), 3);
        assert_eq!(column_from_visible_column("abc", -3, 4), 0);
        // inside a tab: nearest boundary, ties go before
        assert_eq!(column_from_visible_column("\tx", 2, 4), 0);
        assert_eq!(column_from_visible_column("\tx", 3, 4), 1);
        // inside a full-width char (tie goes before)
        assert_eq!(column_from_visible_column("\u{4e2d}a", 1, 4), 0);
        assert_eq!(column_from_visible_column("\u{4e2d}a", 2, 4), 3);
        // never inside a cluster
        assert_eq!(column_from_visible_column("e\u{301}x", 1, 4), 3);
    }
}
