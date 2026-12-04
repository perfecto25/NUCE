//! Line breaking for word wrap: a port of VS Code's `MonospaceLineBreaksComputerFactory`
//! (`monospaceLineBreaksComputer.ts`, `createLineBreaks` and `computeWrappedTextIndentLength`,
//! wrapping strategy `simple`) and the default `wordWrapBreakAfterCharacters` /
//! `wordWrapBreakBeforeCharacters` of `editorOptions.ts`. MIT, Microsoft Corporation.
//!
//! Differences from the TypeScript original, all deliberate:
//! - Offsets are UTF-8 byte offsets, and the line is walked by grapheme cluster, so a break is
//!   never inside a cluster (this also covers surrogate pairs).
//! - Widths come from [`crate::columns::advance`] (the visible-column definition of the spec:
//!   full-width and emoji clusters count 2, a tab goes to the next multiple of `tabSize`), not
//!   from pixel widths. With a monospace font the two decisions are equal.
//! - Injected text, `wordBreak: keepAll` and `wrapOnEscapedLineFeeds` do not exist in Nuce.

use crate::columns::advance;
use crate::options::WrappingIndent;
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

/// VS Code's default `editor.wordWrapBreakAfterCharacters`.
pub const DEFAULT_BREAK_AFTER: &str = " \t})]?|/&.,;¢°′″‰℃、。｡､￠，．：；？！％・･ゝゞヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻ｧｨｩｪｫｬｭｮｯｰ”〉》」』】〕）］｝｣";
/// VS Code's default `editor.wordWrapBreakBeforeCharacters`.
pub const DEFAULT_BREAK_BEFORE: &str = "([{‘“〈《「『【〔（［｛｢£¥＄￡￥+＋";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    None,
    Before,
    After,
    /// Han and Kana.
    Ideographic,
}

/// VS Code `WrappingCharacterClassifier`.
#[derive(Clone, Debug)]
pub struct BreakClassifier {
    latin1: [Class; 256],
    other: HashMap<char, Class>,
}

impl Default for BreakClassifier {
    fn default() -> Self {
        Self::new(DEFAULT_BREAK_BEFORE, DEFAULT_BREAK_AFTER)
    }
}

impl BreakClassifier {
    /// Break-after wins over break-before for a character in both sets (VS Code sets
    /// break-before first).
    #[must_use]
    pub fn new(break_before: &str, break_after: &str) -> Self {
        let mut c = Self {
            latin1: [Class::None; 256],
            other: HashMap::new(),
        };
        for (set, class) in [(break_before, Class::Before), (break_after, Class::After)] {
            for ch in set.chars() {
                if (ch as u32) < 256 {
                    c.latin1[ch as usize] = class;
                } else {
                    c.other.insert(ch, class);
                }
            }
        }
        c
    }

    fn get(&self, ch: char) -> Class {
        let u = ch as u32;
        if u < 256 {
            return self.latin1[u as usize];
        }
        if u > 0xFFFF {
            // A surrogate pair in UTF-16: class NONE.
            return Class::None;
        }
        if matches!(u, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF) {
            return Class::Ideographic;
        }
        self.other.get(&ch).copied().unwrap_or(Class::None)
    }
}

/// Lines longer than this many bytes are not wrapped (a known limitation): they stay one view
/// line, and the breaker does not look at their content.
pub const MAX_WRAPPED_LINE_BYTES: usize = 1_048_576;

/// How one model line wraps: where each continuation view line starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineBreaks {
    /// UTF-8 byte offsets (model coordinates) at which view lines 1.. start; ascending, > 0.
    pub offsets: Vec<u32>,
    /// Visible columns the continuation view lines are indented by (`wrappingIndent` = `same`).
    pub indent: u32,
}

impl LineBreaks {
    /// Number of view lines the model line occupies.
    #[must_use]
    pub fn view_line_count(&self) -> u32 {
        u32::try_from(self.offsets.len() + 1).unwrap_or(u32::MAX)
    }
}

/// VS Code `computeWrappedTextIndentLength` for `wrappingIndent` = `same`: the visible width of
/// the leading whitespace, or 0 when that width plus 2 (a full-width character) exceeds the
/// wrapping column, or when the line is blank.
#[must_use]
pub fn wrapped_text_indent_length(
    text: &str,
    tab_size: u32,
    wrapping_column: u32,
    indent: WrappingIndent,
) -> u32 {
    let WrappingIndent::Same = indent;
    let tab = tab_size.max(1);
    let Some(first) = text.bytes().position(|b| b != b' ' && b != b'\t') else {
        return 0;
    };
    let mut width = 0u32;
    for b in text.bytes().take(first) {
        width += if b == b'\t' { tab - width % tab } else { 1 };
    }
    if width + 2 > wrapping_column {
        0
    } else {
        width
    }
}

/// VS Code `canBreak` (with `keepAll` off): Kinsoku Shori.
fn can_break(prev_class: Class, ch: char, class: Class) -> bool {
    ch != ' '
        && ((prev_class == Class::After && class != Class::After)
            || (prev_class != Class::Before && class == Class::Before)
            || (prev_class == Class::Ideographic && class != Class::After)
            || (class == Class::Ideographic && prev_class != Class::Before))
}

/// Whether the ASCII fast path proves the line cannot wrap: no more bytes than the wrapping
/// column, all ASCII, no tab.
#[must_use]
pub fn fits_without_wrapping(text: &str, wrapping_column: u32) -> bool {
    text.len() <= wrapping_column as usize && text.bytes().all(|b| b < 0x80 && b != b'\t')
}

/// VS Code `createLineBreaks`. `wrapping_column` is in visible columns (at least 1). Returns
/// `None` when the line does not wrap.
#[must_use]
pub fn create_line_breaks(
    classifier: &BreakClassifier,
    text: &str,
    tab_size: u32,
    wrapping_column: u32,
    wrapping_indent: WrappingIndent,
) -> Option<LineBreaks> {
    if text.len() > MAX_WRAPPED_LINE_BYTES {
        return None;
    }
    let col = wrapping_column.max(1);
    if fits_without_wrapping(text, col) {
        return None;
    }
    let tab = tab_size.max(1);
    let indent = wrapped_text_indent_length(text, tab, col, wrapping_indent);
    let wrapped_col = i64::from(col) - i64::from(indent);

    let mut offsets: Vec<u32> = Vec::new();
    let mut breaking_col = i64::from(col);
    let mut break_offset = 0usize;
    let mut break_vis = 0i64;

    let mut clusters = text.grapheme_indices(true);
    let (_, first) = clusters.next()?;
    let first_char = first.chars().next()?;
    let mut prev_class = classifier.get(first_char);
    let mut vis = i64::from(advance(first_char, 0, tab));

    for (i, cluster) in clusters {
        let Some(ch) = cluster.chars().next() else {
            continue;
        };
        let class = classifier.get(ch);
        let width = i64::from(advance(ch, u32::try_from(vis).unwrap_or(u32::MAX), tab)) - vis;

        if can_break(prev_class, ch, class) {
            break_offset = i;
            break_vis = vis;
        }
        vis += width;

        if vis > breaking_col {
            // Break at least before this cluster.
            if break_offset == 0 || vis - break_vis > wrapped_col {
                break_offset = i;
                break_vis = vis - width;
            }
            let line_start = offsets.last().map_or(0, |&o| o as usize);
            if break_offset > line_start {
                offsets.push(u32::try_from(break_offset).unwrap_or(u32::MAX));
                breaking_col = break_vis + wrapped_col;
                break_offset = 0;
            }
        }
        prev_class = class;
    }

    if offsets.is_empty() {
        None
    } else {
        Some(LineBreaks { offsets, indent })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cl() -> BreakClassifier {
        BreakClassifier::default()
    }

    /// The segments of `text`.
    fn segments(text: &str, tab: u32, col: u32) -> Vec<String> {
        match create_line_breaks(&cl(), text, tab, col, WrappingIndent::Same) {
            None => vec![text.to_string()],
            Some(b) => {
                let mut out = Vec::new();
                let mut start = 0usize;
                for &o in &b.offsets {
                    out.push(text[start..o as usize].to_string());
                    start = o as usize;
                }
                out.push(text[start..].to_string());
                out
            }
        }
    }

    // spec: editor-view/word-wrap
    #[test]
    fn a_line_over_one_mebibyte_is_not_wrapped() {
        let big = "ab ".repeat(MAX_WRAPPED_LINE_BYTES / 3 + 1);
        assert!(big.len() > MAX_WRAPPED_LINE_BYTES);
        assert!(create_line_breaks(&cl(), &big, 4, 10, WrappingIndent::Same).is_none());
        // exactly at the limit it still wraps
        let at_limit = "ab ".repeat(MAX_WRAPPED_LINE_BYTES / 3);
        assert!(at_limit.len() <= MAX_WRAPPED_LINE_BYTES);
        assert!(create_line_breaks(&cl(), &at_limit, 4, 10, WrappingIndent::Same).is_some());
    }

    // spec: editor-view/word-wrap
    #[test]
    fn wrap_at_a_space() {
        assert_eq!(segments("aaaa bbbb cccc", 4, 10), ["aaaa bbbb ", "cccc"]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn hard_break_without_break_opportunities() {
        assert_eq!(segments("abcdefghij", 4, 4), ["abcd", "efgh", "ij"]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn wrapping_indent_is_the_leading_whitespace() {
        let b = create_line_breaks(&cl(), "    aaaa bbbb cccc", 4, 12, WrappingIndent::Same)
            .expect("wraps");
        assert_eq!(b.indent, 4);
        assert_eq!(
            segments("    aaaa bbbb cccc", 4, 12),
            ["    aaaa ", "bbbb ", "cccc"]
        );
        // a tab counts to the next tab stop
        let b = create_line_breaks(&cl(), "\tabcdefghijklmnop", 4, 12, WrappingIndent::Same)
            .expect("wraps");
        assert_eq!(b.indent, 4);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn indent_is_dropped_when_it_leaves_no_room() {
        // indent 10 + 2 > 11
        assert_eq!(
            wrapped_text_indent_length("          x", 4, 11, WrappingIndent::Same),
            0
        );
        // indent 9 + 2 <= 11 keeps it
        assert_eq!(
            wrapped_text_indent_length("         x", 4, 11, WrappingIndent::Same),
            9
        );
        assert_eq!(
            wrapped_text_indent_length("      ", 4, 80, WrappingIndent::Same),
            0
        );
    }

    // spec: editor-view/word-wrap
    #[test]
    fn fast_path_and_exact_fit() {
        assert!(fits_without_wrapping("abcd", 4));
        assert!(!fits_without_wrapping("abcde", 4));
        assert!(!fits_without_wrapping("a\tb", 40));
        assert!(!fits_without_wrapping("\u{e9}", 40));
        assert_eq!(segments("abcd", 4, 4), ["abcd"]);
        assert_eq!(segments("", 4, 4), [""]);
        assert_eq!(segments("a", 4, 1), ["a"]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn breaks_after_punctuation_and_before_open_brackets() {
        // break-after `/`: prefer breaking after it
        assert_eq!(segments("abc/defghij", 4, 8), ["abc/", "defghij"]);
        // break-before `(`
        assert_eq!(segments("abcdef(ghijk", 4, 9), ["abcdef", "(ghijk"]);
        // runs of break-after characters stay together
        assert_eq!(segments("ab...cdefgh", 4, 6), ["ab...", "cdefgh"]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn prefers_the_last_break_opportunity_that_fits() {
        assert_eq!(segments("a bcdefghijkl", 4, 6), ["a ", "bcdefg", "hijkl"]);
        assert_eq!(segments("aa bb cc dd", 4, 6), ["aa bb ", "cc dd"]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn full_width_characters_count_two() {
        // five CJK ideographs are 10 columns; ideographs break anywhere
        assert_eq!(
            segments("\u{4e2d}\u{6587}\u{4e2d}\u{6587}\u{4e2d}", 4, 6),
            ["\u{4e2d}\u{6587}\u{4e2d}", "\u{6587}\u{4e2d}"]
        );
        // a width-2 character that does not fit moves to the next line
        assert_eq!(
            segments("abc\u{ff21}\u{ff22}", 4, 4),
            ["abc", "\u{ff21}\u{ff22}"]
        );
    }

    // spec: editor-view/word-wrap
    #[test]
    fn hard_breaks_never_split_a_grapheme_or_surrogate_pair() {
        // e + combining acute is one cluster of width 1
        let t = "ae\u{301}bcde\u{301}f";
        for col in 1..=4 {
            for seg in segments(t, 4, col) {
                assert!(
                    !seg.starts_with('\u{301}'),
                    "col {col}: segment starts with a combining mark"
                );
            }
        }
        // an astral emoji is never split, even at width 1
        let t = "\u{1F600}\u{1F600}\u{1F600}";
        assert_eq!(segments(t, 4, 2), ["\u{1F600}", "\u{1F600}", "\u{1F600}"]);
        assert_eq!(segments(t, 4, 1), ["\u{1F600}", "\u{1F600}", "\u{1F600}"]);
        // a ZWJ family emoji stays whole
        let fam = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let t = format!("ab{fam}cd");
        let segs = segments(&t, 4, 3);
        assert!(segs.iter().any(|s| s.contains(fam)), "{segs:?}");
    }

    // spec: editor-view/word-wrap
    #[test]
    fn tabs_expand_to_tab_stops() {
        // a tab at column 2 is 2 wide (tab size 4)
        assert_eq!(segments("ab\tcdef", 4, 5), ["ab\t", "cdef"]);
        assert_eq!(segments("\t\t\t", 4, 8), ["\t\t", "\t"]);
    }

    // spec: editor-view/word-wrap
    #[test]
    fn segments_concatenate_to_the_line_and_fit() {
        // property: every segment fits the wrapping column (plus indent for continuations)
        let lines = [
            "the quick brown fox jumps over the lazy dog (and some, more; text)/path/to/file",
            "    indented line with several words that will need wrapping a few times over",
            "\tmixed\ttabs\tand spaces \u{4e2d}\u{6587} text \u{1F600} done",
        ];
        for line in lines {
            for col in 3..30 {
                let b = create_line_breaks(&cl(), line, 4, col, WrappingIndent::Same);
                let segs = segments(line, 4, col);
                assert_eq!(segs.concat(), line);
                let indent = b.as_ref().map_or(0, |b| b.indent);
                // Tab stops are measured from the start of the model line (as in VS Code).
                let mut abs = 0u32;
                for (i, s) in segs.iter().enumerate() {
                    let start = abs;
                    let mut graphemes = 0;
                    for g in s.graphemes(true) {
                        abs = advance(g.chars().next().unwrap_or(' '), abs, 4);
                        graphemes += 1;
                    }
                    let limit = if i == 0 { col } else { col - indent };
                    // a single over-wide cluster may exceed the column
                    assert!(
                        abs - start <= limit || graphemes == 1,
                        "{line:?} col {col}: {s:?}"
                    );
                }
            }
        }
    }
}
