//! Editor colors: the Dark Modern values (resolved through `dark_modern.json` → `dark_plus.json`
//! → `dark_vs.json` → the color registry defaults). A theme change later replaces the
//! constructor.

use nuce_render::Color;

/// The colors the editor paints with, named after the VS Code color keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorColors {
    /// `editor.background`
    pub background: Color,
    /// `editor.foreground`
    pub foreground: Color,
    /// `editorLineNumber.foreground`
    pub line_number: Color,
    /// `editorLineNumber.activeForeground`
    pub line_number_active: Color,
    /// `editorCursor.foreground`
    pub cursor: Color,
    /// `editor.selectionBackground`
    pub selection: Color,
    /// `editor.inactiveSelectionBackground`
    pub inactive_selection: Color,
    /// `editor.lineHighlightBorder`
    pub line_highlight_border: Color,
    /// `editorIndentGuide.background1`
    pub indent_guide: Color,
    /// `editorIndentGuide.activeBackground1`
    pub indent_guide_active: Color,
    /// `editor.rangeHighlightBackground`
    pub range_highlight: Color,
    /// `scrollbarSlider.background`
    pub slider: Color,
    /// `scrollbarSlider.hoverBackground`
    pub slider_hover: Color,
    /// `scrollbarSlider.activeBackground`
    pub slider_active: Color,
}

impl EditorColors {
    /// The Dark Modern theme.
    #[must_use]
    pub const fn dark_modern() -> Self {
        Self {
            background: Color::rgb(0x1F, 0x1F, 0x1F),
            foreground: Color::rgb(0xCC, 0xCC, 0xCC),
            line_number: Color::rgb(0x6E, 0x76, 0x81),
            line_number_active: Color::rgb(0xCC, 0xCC, 0xCC),
            cursor: Color::rgb(0xAE, 0xAF, 0xAD),
            selection: Color::rgb(0x26, 0x4F, 0x78),
            inactive_selection: Color::rgb(0x3A, 0x3D, 0x41),
            line_highlight_border: Color::rgb(0x28, 0x28, 0x28),
            indent_guide: Color::rgb(0x40, 0x40, 0x40),
            indent_guide_active: Color::rgb(0x70, 0x70, 0x70),
            range_highlight: Color::rgba(0xFF, 0xFF, 0xFF, 0x0B),
            slider: Color::rgba(0x79, 0x79, 0x79, 0x66),
            slider_hover: Color::rgba(0x64, 0x64, 0x64, 0xB3),
            slider_active: Color::rgba(0xBF, 0xBF, 0xBF, 0x66),
        }
    }
}

impl Default for EditorColors {
    fn default() -> Self {
        Self::dark_modern()
    }
}

/// Colors of the interim Go to Line box. VS Code draws Go to Line in the Quick Input widget
/// (`quickInput.background` and `input.*` keys); until that widget exists the box borrows
/// Dark Modern's values for those keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GotoBoxColors {
    /// `quickInput.background`
    pub background: Color,
    /// `widget.border`
    pub border: Color,
    /// `input.background`
    pub input_background: Color,
    /// `input.border`
    pub input_border: Color,
}

impl GotoBoxColors {
    #[must_use]
    pub const fn dark_modern() -> Self {
        Self {
            background: Color::rgb(0x22, 0x22, 0x22),
            border: Color::rgb(0x31, 0x31, 0x31),
            input_background: Color::rgb(0x31, 0x31, 0x31),
            input_border: Color::rgb(0x3C, 0x3C, 0x3C),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_modern_matches_the_design_table() {
        let c = EditorColors::dark_modern();
        assert_eq!(c.background, Color::hex(0x1F_1F1F));
        assert_eq!(c.foreground, Color::hex(0xCC_CCCC));
        assert_eq!(c.line_number, Color::hex(0x6E_7681));
        assert_eq!(c.line_number_active, Color::hex(0xCC_CCCC));
        assert_eq!(c.cursor, Color::hex(0xAE_AFAD));
        assert_eq!(c.selection, Color::hex(0x26_4F78));
        assert_eq!(c.inactive_selection, Color::hex(0x3A_3D41));
        assert_eq!(c.line_highlight_border, Color::hex(0x28_2828));
        assert_eq!(c.indent_guide, Color::hex(0x40_4040));
        assert_eq!(c.indent_guide_active, Color::hex(0x70_7070));
        assert_eq!(c.range_highlight, Color::rgba(255, 255, 255, 0x0B));
        assert_eq!(c.slider, Color::rgba(0x79, 0x79, 0x79, 0x66));
        assert_eq!(c.slider_hover, Color::rgba(0x64, 0x64, 0x64, 0xB3));
        assert_eq!(c.slider_active, Color::rgba(0xBF, 0xBF, 0xBF, 0x66));
    }
}
