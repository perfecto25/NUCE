//! Horizontal editor layout.
//!
//! Port of VS Code `EditorLayoutInfoComputer.computeLayout` (`editorOptions.ts`) with the
//! minimap disabled. MIT, Microsoft Corporation.

use crate::js_round;
use crate::metrics::FontMetrics;
use crate::options::{EditorOptions, LineNumbers};

/// Vertical scrollbar width (`scrollbar.verticalScrollbarSize`).
pub const VERTICAL_SCROLLBAR_WIDTH: f64 = 14.0;
/// Horizontal scrollbar height (`scrollbar.horizontalScrollbarSize`).
pub const HORIZONTAL_SCROLLBAR_HEIGHT: f64 = 12.0;

/// Computed layout, left to right, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutInfo {
    pub width: f64,
    pub height: f64,
    pub glyph_margin_left: f64,
    pub glyph_margin_width: f64,
    pub line_numbers_left: f64,
    pub line_numbers_width: f64,
    pub decorations_left: f64,
    pub decorations_width: f64,
    pub content_left: f64,
    pub content_width: f64,
    pub viewport_column: u32,
}

/// Number of decimal digits of `n` (at least 1).
#[must_use]
pub fn digit_count(n: u32) -> u32 {
    n.checked_ilog10().map_or(1, |l| l + 1)
}

impl LayoutInfo {
    /// Pure function of options, metrics, size and line count.
    #[must_use]
    pub fn compute(
        options: &EditorOptions,
        metrics: &FontMetrics,
        width: f64,
        height: f64,
        line_count: u32,
    ) -> Self {
        let glyph_margin_width = if options.glyph_margin {
            metrics.line_height
        } else {
            0.0
        };
        let line_numbers_left = glyph_margin_width;
        let line_numbers_width = if options.line_numbers == LineNumbers::Off {
            0.0
        } else {
            let digits = digit_count(line_count).max(options.line_numbers_min_chars);
            js_round(f64::from(digits) * metrics.max_digit_width)
        };
        let decorations_width =
            options.line_decorations_width + if options.folding { 16.0 } else { 0.0 };
        let decorations_left = line_numbers_left + line_numbers_width;
        let content_left = decorations_left + decorations_width;
        let content_width = width - content_left;
        let cols =
            ((content_width - VERTICAL_SCROLLBAR_WIDTH - 2.0) / metrics.typical_halfwidth).floor();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let viewport_column = cols.max(1.0) as u32;
        Self {
            width,
            height,
            glyph_margin_left: 0.0,
            glyph_margin_width,
            line_numbers_left,
            line_numbers_width,
            decorations_left,
            decorations_width,
            content_left,
            content_width,
            viewport_column,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics() -> FontMetrics {
        FontMetrics::from_advances(19.0, 8.4, &[8.4, 8.0], 8.4)
    }

    // spec: editor-view/editor-layout
    #[test]
    fn default_gutter() {
        let m = metrics();
        let l = LayoutInfo::compute(&EditorOptions::default(), &m, 800.0, 600.0, 120);
        let lnw = js_round(5.0 * m.max_digit_width);
        assert_eq!(l.glyph_margin_width, 19.0);
        assert_eq!(l.line_numbers_left, 19.0);
        assert_eq!(l.line_numbers_width, lnw);
        assert_eq!(l.decorations_width, 26.0);
        assert_eq!(l.content_left, 19.0 + lnw + 26.0);
        assert_eq!(l.content_width, 800.0 - l.content_left);
        assert_eq!(
            f64::from(l.viewport_column),
            ((l.content_width - 16.0) / 8.4).floor()
        );
    }

    // spec: editor-view/editor-layout
    #[test]
    fn gutter_grows_with_the_line_count() {
        let m = metrics();
        let o = EditorOptions::default();
        let a = LayoutInfo::compute(&o, &m, 800.0, 600.0, 99_999);
        let b = LayoutInfo::compute(&o, &m, 800.0, 600.0, 100_000);
        assert_eq!(a.line_numbers_width, js_round(5.0 * m.max_digit_width));
        assert_eq!(b.line_numbers_width, js_round(6.0 * m.max_digit_width));
        assert_eq!(
            b.content_left - a.content_left,
            b.line_numbers_width - a.line_numbers_width
        );
    }

    // spec: editor-view/editor-layout
    #[test]
    fn gutter_parts_can_be_turned_off() {
        let o = EditorOptions {
            glyph_margin: false,
            folding: false,
            line_numbers: LineNumbers::Off,
            ..EditorOptions::default()
        };
        let l = LayoutInfo::compute(&o, &metrics(), 800.0, 600.0, 120);
        assert_eq!(l.content_left, 10.0);
    }

    // spec: editor-view/editor-layout
    #[test]
    fn layout_is_recomputed_for_a_new_size() {
        let m = metrics();
        let o = EditorOptions::default();
        let a = LayoutInfo::compute(&o, &m, 800.0, 600.0, 10);
        let b = LayoutInfo::compute(&o, &m, 400.0, 600.0, 10);
        assert!(b.viewport_column < a.viewport_column);
        assert_eq!(
            LayoutInfo::compute(&o, &m, 10.0, 600.0, 10).viewport_column,
            1
        );
    }

    #[test]
    fn digit_counts() {
        assert_eq!(digit_count(0), 1);
        assert_eq!(digit_count(9), 1);
        assert_eq!(digit_count(10), 2);
        assert_eq!(digit_count(100_000), 6);
    }
}
