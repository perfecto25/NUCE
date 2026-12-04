//! Indent guides: ports of VS Code's `GuidesTextModelPart.getLinesIndentGuides` and
//! `getActiveIndentGuide` (with `offSide` false: no language folding rules yet) and of
//! `computeIndentLevel`. MIT, Microsoft Corporation.
//!
//! Line indexes here are 0-based model lines. Scans for the surrounding content lines of a blank
//! line, and for the extent of the active block, never go further than [`SCAN_LIMIT`] lines
//! from the lines being drawn.
//!
//! A line with indentation level *n* has *n* guides, at visible columns 0, `tabSize`, …,
//! `(n - 1) × tabSize` (VS Code's `IndentGuidesOverlay` draws the guide of level *k* at the
//! column where the *k*th indent starts). The active block highlights only its own level.

use nuce_text::TextBuffer;
use std::collections::HashMap;

/// How far (in lines) context scans reach beyond the lines being drawn.
pub const SCAN_LIMIT: u32 = 1000;

/// VS Code `computeIndentLevel`: the visible width of the line's leading whitespace (tabs go to
/// the next multiple of `tab_size`), or `None` when the line is empty or only whitespace.
#[must_use]
pub fn compute_indent_level(line: &str, tab_size: u32) -> Option<u32> {
    let tab = tab_size.max(1);
    let mut indent = 0u32;
    for c in line.chars() {
        match c {
            ' ' => indent += 1,
            '\t' => indent = indent - indent % tab + tab,
            _ => return Some(indent),
        }
    }
    None
}

/// The block that holds the primary cursor (VS Code `IActiveIndentGuideInfo`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveGuide {
    /// First line of the block (0-based).
    pub start_line: u32,
    /// Last line of the block (0-based, inclusive).
    pub end_line: u32,
    /// Indentation level of the block; its guide is the active one.
    pub indent: u32,
}

/// Indent levels with a small per-computation cache (the active-guide scan asks for the same
/// line several times).
pub struct Levels<'a> {
    buf: &'a TextBuffer,
    tab: u32,
    count: i64,
    cache: HashMap<i64, i64>,
}

impl<'a> Levels<'a> {
    /// A level cache for one frame; share it between the calls below.
    #[must_use]
    pub fn new(buf: &'a TextBuffer, tab: u32) -> Self {
        Self {
            buf,
            tab: tab.max(1),
            count: i64::from(buf.line_count()),
            cache: HashMap::new(),
        }
    }

    /// `_computeIndentLevel`: -1 for a blank line.
    fn at(&mut self, index: i64) -> i64 {
        if let Some(v) = self.cache.get(&index) {
            return *v;
        }
        let v = u32::try_from(index).ok().map_or(-1, |i| {
            self.buf
                .leading_whitespace_width(i, self.tab)
                .map_or(-1, i64::from)
        });
        self.cache.insert(index, v);
        v
    }

    /// The nearest content line at or above `from` (down to `limit_lo`), as `(index, indent)`.
    fn find_above(&mut self, from: i64, limit_lo: i64) -> (i64, i64) {
        let mut i = from;
        while i >= limit_lo.max(0) {
            let v = self.at(i);
            if v >= 0 {
                return (i, v);
            }
            i -= 1;
        }
        (-1, -1)
    }

    /// The nearest content line at or below `from` (up to `limit_hi`).
    fn find_below(&mut self, from: i64, limit_hi: i64) -> (i64, i64) {
        let mut i = from;
        while i < self.count && i <= limit_hi {
            let v = self.at(i);
            if v >= 0 {
                return (i, v);
            }
            i += 1;
        }
        (-1, -1)
    }
}

/// `_getIndentLevelForWhitespaceLine` with `offSide` false.
fn whitespace_line_level(above: i64, below: i64, tab: i64) -> i64 {
    if above == -1 || below == -1 {
        0
    } else if above < below {
        1 + above / tab
    } else if above == below {
        (below + tab - 1) / tab
    } else {
        1 + below / tab
    }
}

fn ceil_div(a: i64, tab: i64) -> i64 {
    (a + tab - 1) / tab
}

fn to_u32(v: i64) -> u32 {
    u32::try_from(v.max(0)).unwrap_or(u32::MAX)
}

/// `getLinesIndentGuides` for model lines `start..=end`: the indentation level (number of
/// guides) of each.
#[must_use]
pub fn lines_indent_guides(buf: &TextBuffer, start: u32, end: u32, tab_size: u32) -> Vec<u32> {
    lines_indent_guides_with(&mut Levels::new(buf, tab_size), start, end)
}

/// [`lines_indent_guides`] over a shared level cache.
#[must_use]
pub fn lines_indent_guides_with(lv: &mut Levels<'_>, start: u32, end: u32) -> Vec<u32> {
    let buf = lv.buf;
    let tab = i64::from(lv.tab);
    let end = end.min(buf.line_count().saturating_sub(1));
    let mut result = Vec::with_capacity((end.saturating_sub(start) + 1) as usize);
    let (mut above_idx, mut above_indent) = (-2i64, -1i64);
    let (mut below_idx, mut below_indent) = (-2i64, -1i64);
    let limit = i64::from(SCAN_LIMIT);
    for line in start..=end {
        let idx = i64::from(line);
        let current = lv.at(idx);
        if current >= 0 {
            above_idx = idx;
            above_indent = current;
            result.push(to_u32(ceil_div(current, tab)));
            continue;
        }
        if above_idx == -2 {
            (above_idx, above_indent) = lv.find_above(idx - 1, i64::from(start) - limit);
        }
        if below_idx != -1 && (below_idx == -2 || below_idx < idx) {
            (below_idx, below_indent) = lv.find_below(idx, i64::from(end) + limit);
        }
        result.push(to_u32(whitespace_line_level(
            above_indent,
            below_indent,
            tab,
        )));
    }
    result
}

/// `getActiveIndentGuide` for the cursor on model line `line`, looking no further than the
/// lines `min_line..=max_line`.
#[must_use]
pub fn active_indent_guide(
    buf: &TextBuffer,
    line: u32,
    min_line: u32,
    max_line: u32,
    tab_size: u32,
) -> ActiveGuide {
    active_indent_guide_with(&mut Levels::new(buf, tab_size), line, min_line, max_line)
}

/// [`active_indent_guide`] over a shared level cache.
#[must_use]
#[allow(clippy::too_many_lines)] // a direct port; splitting it would obscure the correspondence
pub fn active_indent_guide_with(
    lv: &mut Levels<'_>,
    line: u32,
    min_line: u32,
    max_line: u32,
) -> ActiveGuide {
    let tab = i64::from(lv.tab);
    let line_count = lv.count;
    // 1-based, like the original.
    let line_number = i64::from(line) + 1;
    let (min_ln, max_ln) = (i64::from(min_line) + 1, i64::from(max_line) + 1);
    let limit = i64::from(SCAN_LIMIT);

    let (mut up_above_idx, mut up_above_indent) = (-2i64, -1i64);
    let (mut up_below_idx, mut up_below_indent) = (-2i64, -1i64);
    let (mut down_above_idx, mut down_above_indent) = (-2i64, -1i64);
    let (mut down_below_idx, mut down_below_indent) = (-2i64, -1i64);

    let mut start_ln = 0i64;
    let mut end_ln = 0i64;
    let mut go_up = true;
    let mut go_down = true;
    let mut indent = 0i64;
    let mut initial_indent = 0i64;

    let mut distance = 0i64;
    while go_up || go_down {
        let up_ln = line_number - distance;
        let down_ln = line_number + distance;

        if distance > 1 && (up_ln < 1 || up_ln < min_ln) {
            go_up = false;
        }
        if distance > 1 && (down_ln > line_count || down_ln > max_ln) {
            go_down = false;
        }
        if distance > 50_000 {
            go_up = false;
            go_down = false;
        }

        let mut up_level = -1i64;
        if go_up && up_ln >= 1 {
            let current = lv.at(up_ln - 1);
            if current >= 0 {
                up_below_idx = up_ln - 1;
                up_below_indent = current;
                up_level = ceil_div(current, tab);
            } else {
                // up_resolveIndents
                if up_above_idx != -1 && (up_above_idx == -2 || up_above_idx > up_ln - 1) {
                    (up_above_idx, up_above_indent) = lv.find_above(up_ln - 2, min_ln - 1 - limit);
                }
                if up_below_idx == -2 {
                    (up_below_idx, up_below_indent) = lv.find_below(up_ln, max_ln + limit);
                }
                up_level = whitespace_line_level(up_above_indent, up_below_indent, tab);
            }
        }

        let mut down_level = -1i64;
        if go_down && down_ln <= line_count {
            let current = lv.at(down_ln - 1);
            if current >= 0 {
                down_above_idx = down_ln - 1;
                down_above_indent = current;
                down_level = ceil_div(current, tab);
            } else {
                // down_resolveIndents
                if down_above_idx == -2 {
                    (down_above_idx, down_above_indent) =
                        lv.find_above(down_ln - 2, min_ln - limit);
                }
                if down_below_idx != -1 && (down_below_idx == -2 || down_below_idx < down_ln - 1) {
                    (down_below_idx, down_below_indent) = lv.find_below(down_ln, max_ln + limit);
                }
                down_level = whitespace_line_level(down_above_indent, down_below_indent, tab);
            }
        }

        if distance == 0 {
            initial_indent = up_level;
            distance += 1;
            continue;
        }

        if distance == 1 {
            if down_ln <= line_count && down_level >= 0 && initial_indent + 1 == down_level {
                // The beginning of a scope: the child scope's guide is the active one.
                go_up = false;
                start_ln = down_ln;
                end_ln = down_ln;
                indent = down_level;
                distance += 1;
                continue;
            }
            if up_ln >= 1 && up_level >= 0 && up_level - 1 == initial_indent {
                // The end of a scope.
                go_down = false;
                start_ln = up_ln;
                end_ln = up_ln;
                indent = up_level;
                distance += 1;
                continue;
            }
            start_ln = line_number;
            end_ln = line_number;
            indent = initial_indent;
            if indent == 0 {
                return ActiveGuide {
                    start_line: to_u32(start_ln - 1),
                    end_line: to_u32(end_ln - 1),
                    indent: 0,
                };
            }
        }

        if go_up {
            if up_level >= indent {
                start_ln = up_ln;
            } else {
                go_up = false;
            }
        }
        if go_down {
            if down_level >= indent {
                end_ln = down_ln;
            } else {
                go_down = false;
            }
        }
        distance += 1;
    }
    ActiveGuide {
        start_line: to_u32(start_ln - 1),
        end_line: to_u32(end_ln - 1),
        indent: to_u32(indent),
    }
}

/// The guides of a range of model lines, ready to draw.
#[derive(Clone, Debug, Default)]
pub struct Guides {
    first_line: u32,
    levels: Vec<u32>,
    active: Option<ActiveGuide>,
}

impl Guides {
    /// Computes the levels of model lines `first..=last`, and (when `cursor_line` is given) the
    /// active block.
    #[must_use]
    pub fn compute(
        buf: &TextBuffer,
        first: u32,
        last: u32,
        tab_size: u32,
        cursor_line: Option<u32>,
    ) -> Self {
        let mut lv = Levels::new(buf, tab_size);
        let levels = lines_indent_guides_with(&mut lv, first, last);
        let active = cursor_line.and_then(|c| {
            let lo = first.saturating_sub(SCAN_LIMIT);
            let hi = last.saturating_add(SCAN_LIMIT);
            (c >= lo && c <= hi).then(|| active_indent_guide_with(&mut lv, c, lo, hi))
        });
        Self {
            first_line: first,
            levels,
            active,
        }
    }

    /// The number of guides on a model line.
    #[must_use]
    pub fn level(&self, model_line: u32) -> u32 {
        model_line
            .checked_sub(self.first_line)
            .and_then(|i| self.levels.get(i as usize))
            .copied()
            .unwrap_or(0)
    }

    /// The level (1-based) of the guide that is drawn as active on a model line, if any.
    #[must_use]
    pub fn active_level(&self, model_line: u32) -> Option<u32> {
        let a = self.active?;
        (a.indent > 0 && model_line >= a.start_line && model_line <= a.end_line).then_some(a.indent)
    }

    /// The active block, if any.
    #[must_use]
    pub fn active(&self) -> Option<ActiveGuide> {
        self.active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nuce_text::Eol;

    fn buf(t: &str) -> TextBuffer {
        TextBuffer::from_text(t, Eol::Lf)
    }

    #[test]
    fn indent_level_counts_visible_width() {
        assert_eq!(compute_indent_level("    x", 4), Some(4));
        assert_eq!(compute_indent_level("\tx", 4), Some(4));
        assert_eq!(compute_indent_level("  \tx", 4), Some(4));
        assert_eq!(compute_indent_level("   ", 4), None);
        assert_eq!(compute_indent_level("", 4), None);
        assert_eq!(compute_indent_level("x", 4), Some(0));
    }

    #[test]
    fn levels_round_up() {
        let b = buf("a\n  b\n     c\n\td");
        assert_eq!(lines_indent_guides(&b, 0, 3, 4), vec![0, 1, 2, 1]);
    }

    #[test]
    fn blank_lines_take_the_surrounding_block() {
        let b = buf("a\n    b\n\n    c");
        assert_eq!(lines_indent_guides(&b, 0, 3, 4), vec![0, 1, 1, 1]);
        // above shallower than below: inside the region above
        let b = buf("a\n    b\n\n        c");
        assert_eq!(lines_indent_guides(&b, 2, 2, 4), vec![2]);
        // above deeper than below: inside the region that ends below
        let b = buf("        a\n\n    b");
        assert_eq!(lines_indent_guides(&b, 1, 1, 4), vec![2]);
        // top or bottom of the file
        let b = buf("\n    a\n");
        assert_eq!(lines_indent_guides(&b, 0, 2, 4), vec![0, 1, 0]);
    }

    #[test]
    fn active_block_of_a_cursor_inside_a_scope() {
        let b = buf("a\n    b\n    c\nd");
        let a = active_indent_guide(&b, 2, 0, 3, 4);
        assert_eq!(
            a,
            ActiveGuide {
                start_line: 1,
                end_line: 2,
                indent: 1
            }
        );
    }

    #[test]
    fn active_block_at_a_scope_start_is_the_child_scope() {
        let b = buf("a\n    b\n    c\nd");
        let a = active_indent_guide(&b, 0, 0, 3, 4);
        assert_eq!((a.start_line, a.end_line, a.indent), (1, 2, 1));
        // at the closing line of the scope: the scope above it, extended upwards
        let b = buf("a\n    b\n    c\n    d\n}");
        let a = active_indent_guide(&b, 4, 0, 4, 4);
        assert_eq!((a.start_line, a.end_line, a.indent), (1, 3, 1));
    }

    #[test]
    fn no_active_block_at_indent_zero() {
        let b = buf("a\nb\nc");
        assert_eq!(active_indent_guide(&b, 1, 0, 2, 4).indent, 0);
    }

    #[test]
    fn scans_are_bounded() {
        let mut t = String::from("a\n");
        t.push_str(&"\n".repeat(5000));
        t.push_str("    b");
        let b = buf(&t);
        // the context is further than SCAN_LIMIT away: treated as the file's edge
        assert_eq!(lines_indent_guides(&b, 3000, 3000, 4), vec![0]);
    }

    // spec: editor-view/indent-guides
    #[test]
    fn a_huge_single_line_is_never_copied() {
        let mut t = String::from("    ");
        t.push_str(&"x".repeat(32 * 1024 * 1024));
        let b = buf(&t);
        let started = std::time::Instant::now();
        for _ in 0..200 {
            assert_eq!(lines_indent_guides(&b, 0, 0, 4), vec![1]);
            assert_eq!(active_indent_guide(&b, 0, 0, 0, 4).indent, 1);
        }
        // copying the line 400 times would take seconds
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        // a line that is only whitespace for longer than one chunk is blank
        let b = buf(&" ".repeat(1000));
        assert_eq!(compute_indent_level(&b.line(0), 4), None);
        assert_eq!(b.leading_whitespace_width(0, 4), None);
    }
}
