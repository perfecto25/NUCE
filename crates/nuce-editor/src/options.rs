//! `EditorOptions` with VS Code's defaults, and the effective line height.
//!
//! Defaults and line-height rules ported from VS Code `editorOptions.ts` and `fontInfo.ts`
//! (`BareFontInfo._create`, `GOLDEN_LINE_HEIGHT_RATIO`). MIT, Microsoft Corporation.

use crate::js_round;
use nuce_render::FontDefaults;

/// `editor.lineNumbers`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineNumbers {
    On,
    Off,
    Relative,
    Interval,
}

/// `editor.wordWrap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordWrap {
    Off,
    On,
    WordWrapColumn,
    Bounded,
}

/// `editor.wrappingIndent` (only `same` for now).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WrappingIndent {
    Same,
}

/// `editor.renderLineHighlight` (only `line` for now).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderLineHighlight {
    Line,
}

/// Minimum effective line height (VS Code `MINIMUM_LINE_HEIGHT`).
pub const MINIMUM_LINE_HEIGHT: f64 = 8.0;

/// True when built for macOS.
pub const IS_MAC: bool = cfg!(target_os = "macos");

/// Default `editor.fontSize` for the platform.
#[must_use]
pub const fn default_font_size(mac: bool) -> f64 {
    if mac { 12.0 } else { 14.0 }
}

/// The effective line height, like VS Code's `BareFontInfo._create`.
#[must_use]
pub fn effective_line_height_for(font_size: f64, line_height: f64, mac: bool) -> f64 {
    let ratio = if mac { 1.5 } else { 1.35 };
    let mut lh = line_height;
    if lh == 0.0 {
        lh = ratio * font_size;
    } else if lh < MINIMUM_LINE_HEIGHT {
        lh *= font_size;
    }
    js_round(lh).max(MINIMUM_LINE_HEIGHT)
}

/// Editor options (VS Code setting names in the docs).
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq)]
pub struct EditorOptions {
    /// `editor.fontFamily`: the platform monospace default list.
    pub font_family: Vec<String>,
    pub font_size: f64,
    pub line_height: f64,
    pub tab_size: u32,
    pub line_numbers: LineNumbers,
    pub line_numbers_min_chars: u32,
    pub glyph_margin: bool,
    pub folding: bool,
    pub line_decorations_width: f64,
    pub word_wrap: WordWrap,
    pub word_wrap_column: u32,
    pub wrapping_indent: WrappingIndent,
    pub scroll_beyond_last_line: bool,
    pub scroll_beyond_last_column: u32,
    pub mouse_wheel_scroll_sensitivity: f64,
    pub fast_scroll_sensitivity: f64,
    /// `-1` means no limit.
    pub stop_rendering_line_after: i32,
    pub render_line_highlight: RenderLineHighlight,
    pub guides_indentation: bool,
    pub guides_highlight_active_indentation: bool,
    pub cursor_width: f64,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            font_family: FontDefaults::platform().monospace,
            font_size: default_font_size(IS_MAC),
            line_height: 0.0,
            tab_size: 4,
            line_numbers: LineNumbers::On,
            line_numbers_min_chars: 5,
            glyph_margin: true,
            folding: true,
            line_decorations_width: 10.0,
            word_wrap: WordWrap::Off,
            word_wrap_column: 80,
            wrapping_indent: WrappingIndent::Same,
            scroll_beyond_last_line: true,
            scroll_beyond_last_column: 4,
            mouse_wheel_scroll_sensitivity: 1.0,
            fast_scroll_sensitivity: 5.0,
            stop_rendering_line_after: 10000,
            render_line_highlight: RenderLineHighlight::Line,
            guides_indentation: true,
            guides_highlight_active_indentation: true,
            cursor_width: 0.0,
        }
    }
}

impl EditorOptions {
    /// The effective line height for this platform.
    #[must_use]
    pub fn effective_line_height(&self) -> f64 {
        effective_line_height_for(self.font_size, self.line_height, IS_MAC)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: editor-view/editor-options-and-font-metrics
    #[test]
    fn default_line_height() {
        assert_eq!(effective_line_height_for(14.0, 0.0, false), 19.0);
        assert_eq!(effective_line_height_for(12.0, 0.0, true), 18.0);
        let o = EditorOptions::default();
        assert_eq!(o.font_size, if IS_MAC { 12.0 } else { 14.0 });
        assert_eq!(o.effective_line_height(), if IS_MAC { 18.0 } else { 19.0 });
    }

    // spec: editor-view/editor-options-and-font-metrics
    #[test]
    fn line_height_multiplier_and_explicit_value() {
        assert_eq!(effective_line_height_for(14.0, 1.5, false), 21.0);
        assert_eq!(effective_line_height_for(14.0, 22.0, false), 22.0);
        assert_eq!(effective_line_height_for(4.0, 1.0, false), 8.0);
    }

    // spec: editor-view/editor-options-and-font-metrics
    #[test]
    fn defaults_match_vscode() {
        let o = EditorOptions::default();
        assert_eq!(o.tab_size, 4);
        assert_eq!(o.line_numbers, LineNumbers::On);
        assert_eq!(o.line_numbers_min_chars, 5);
        assert!(o.glyph_margin && o.folding);
        assert_eq!(o.line_decorations_width, 10.0);
        assert_eq!(o.word_wrap, WordWrap::Off);
        assert_eq!(o.word_wrap_column, 80);
        assert!(o.scroll_beyond_last_line);
        assert_eq!(o.scroll_beyond_last_column, 4);
        assert_eq!(o.mouse_wheel_scroll_sensitivity, 1.0);
        assert_eq!(o.fast_scroll_sensitivity, 5.0);
        assert_eq!(o.stop_rendering_line_after, 10000);
        assert!(o.guides_indentation && o.guides_highlight_active_indentation);
        assert_eq!(o.cursor_width, 0.0);
    }
}
