//! Editor colors, read from the active [`ColorTheme`] by VS Code color key (a key the theme
//! lacks takes the color registry's default for the theme type, which `ColorTheme::color`
//! applies).

use nuce_render::Color;
use nuce_syntax::{Color as ThemeColor, ColorTheme, ThemeType};

/// The border of the current line is 2 logical pixels wide (`.current-line-exact`) ...
pub const LINE_HIGHLIGHT_BORDER_WIDTH: f32 = 2.0;
/// ... and 1 for high-contrast theme types.
pub const LINE_HIGHLIGHT_BORDER_WIDTH_HIGH_CONTRAST: f32 = 1.0;

/// A theme color as a renderer color.
#[must_use]
pub const fn render_color(c: ThemeColor) -> Color {
    Color::rgba(c.r, c.g, c.b, c.a)
}

fn color(theme: &ColorTheme, key: &str) -> Color {
    theme.color(key).map_or(Color::TRANSPARENT, render_color)
}

/// The colors the editor paints with, named after the VS Code color keys.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// `editor.lineHighlightBackground`, `None` when the theme resolves none. Filled while the
    /// editor is focused.
    pub line_highlight_background: Option<Color>,
    /// `editor.inactiveLineHighlightBackground` (defaults to `editor.lineHighlightBackground`).
    /// Filled while the editor is not focused.
    pub inactive_line_highlight_background: Option<Color>,
    /// `editor.lineHighlightBorder`, `Some` only when the border is drawn: when
    /// `editor.lineHighlightBackground` is unresolved or fully transparent, or the theme itself
    /// defines `editor.lineHighlightBorder` (the `CurrentLineHighlightOverlay` theming rule).
    pub line_highlight_border: Option<Color>,
    /// Width of the current-line border in logical pixels: 2, or 1 for high-contrast types.
    pub line_highlight_border_width: f32,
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
    /// The background of the current line: with focus, `editor.lineHighlightBackground` if it
    /// resolves and else `editor.inactiveLineHighlightBackground` if that does (VS Code's CSS
    /// precedence); without focus, the inactive color.
    #[must_use]
    pub fn line_highlight_fill(&self, focused: bool) -> Option<Color> {
        if focused {
            self.line_highlight_background
                .or(self.inactive_line_highlight_background)
        } else {
            self.inactive_line_highlight_background
        }
    }

    /// Reads every color from `theme`.
    #[must_use]
    pub fn from_theme(theme: &ColorTheme) -> Self {
        let line_highlight = theme.color("editor.lineHighlightBackground");
        let border_drawn =
            line_highlight.is_none_or(|c| c.a == 0) || theme.defines("editor.lineHighlightBorder");
        let high_contrast = matches!(theme.theme_type(), ThemeType::HcDark | ThemeType::HcLight);
        Self {
            background: color(theme, "editor.background"),
            foreground: color(theme, "editor.foreground"),
            line_number: color(theme, "editorLineNumber.foreground"),
            line_number_active: color(theme, "editorLineNumber.activeForeground"),
            cursor: color(theme, "editorCursor.foreground"),
            selection: color(theme, "editor.selectionBackground"),
            inactive_selection: color(theme, "editor.inactiveSelectionBackground"),
            line_highlight_background: line_highlight.map(render_color),
            inactive_line_highlight_background: theme
                .color("editor.inactiveLineHighlightBackground")
                .map(render_color),
            line_highlight_border: if border_drawn {
                theme.color("editor.lineHighlightBorder").map(render_color)
            } else {
                None
            },
            line_highlight_border_width: if high_contrast {
                LINE_HIGHLIGHT_BORDER_WIDTH_HIGH_CONTRAST
            } else {
                LINE_HIGHLIGHT_BORDER_WIDTH
            },
            indent_guide: color(theme, "editorIndentGuide.background1"),
            indent_guide_active: color(theme, "editorIndentGuide.activeBackground1"),
            range_highlight: color(theme, "editor.rangeHighlightBackground"),
            slider: color(theme, "scrollbarSlider.background"),
            slider_hover: color(theme, "scrollbarSlider.hoverBackground"),
            slider_active: color(theme, "scrollbarSlider.activeBackground"),
        }
    }
}

/// Colors of the interim Go to Line box. VS Code draws Go to Line in the Quick Input widget
/// (`quickInput.background` and `input.*` keys); until that widget exists the box reads those
/// keys.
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
    /// `input.foreground`
    pub input_foreground: Color,
}

impl GotoBoxColors {
    #[must_use]
    pub fn from_theme(theme: &ColorTheme) -> Self {
        Self {
            background: color(theme, "quickInput.background"),
            border: color(theme, "widget.border"),
            input_background: color(theme, "input.background"),
            input_border: color(theme, "input.border"),
            input_foreground: color(theme, "input.foreground"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: editor-view/editor-colors-from-the-color-theme
    #[test]
    fn dark_modern_resolves_to_the_previous_constants() {
        // The values the editor hard-coded before it read the theme, now derived from the
        // theme files and registry defaults.
        let c = EditorColors::from_theme(&ColorTheme::load("Dark Modern").unwrap());
        assert_eq!(c.background, Color::hex(0x1F_1F1F));
        assert_eq!(c.foreground, Color::hex(0xCC_CCCC));
        assert_eq!(c.line_number, Color::hex(0x6E_7681));
        assert_eq!(c.line_number_active, Color::hex(0xCC_CCCC));
        assert_eq!(c.cursor, Color::hex(0xAE_AFAD));
        assert_eq!(c.selection, Color::hex(0x26_4F78));
        assert_eq!(c.inactive_selection, Color::hex(0x3A_3D41));
        assert_eq!(c.line_highlight_border, Some(Color::hex(0x28_2828)));
        assert_eq!(c.indent_guide, Color::hex(0x40_4040));
        assert_eq!(c.indent_guide_active, Color::hex(0x70_7070));
        assert_eq!(c.range_highlight, Color::rgba(255, 255, 255, 0x0B));
        assert_eq!(c.slider, Color::rgba(0x79, 0x79, 0x79, 0x66));
        assert_eq!(c.slider_hover, Color::rgba(0x64, 0x64, 0x64, 0xB3));
        assert_eq!(c.slider_active, Color::rgba(0xBF, 0xBF, 0xBF, 0x66));
        let g = GotoBoxColors::from_theme(&ColorTheme::load("Dark Modern").unwrap());
        assert_eq!(g.background, Color::hex(0x22_2222));
        assert_eq!(g.border, Color::hex(0x31_3131));
        assert_eq!(g.input_background, Color::hex(0x31_3131));
        assert_eq!(g.input_border, Color::hex(0x3C_3C3C));
    }

    // spec: editor-view/editor-colors-from-the-color-theme
    #[test]
    fn every_builtin_theme_resolves_every_editor_key() {
        for info in nuce_syntax::theme::builtin_themes() {
            let theme = ColorTheme::load(&info.label).unwrap();
            for key in [
                "editor.background",
                "editor.foreground",
                "editorLineNumber.foreground",
                "editorLineNumber.activeForeground",
                "editorCursor.foreground",
                "editor.selectionBackground",
                "editor.inactiveSelectionBackground",
                "editorIndentGuide.background1",
                "editorIndentGuide.activeBackground1",
                "scrollbarSlider.background",
                "scrollbarSlider.hoverBackground",
                "scrollbarSlider.activeBackground",
                "quickInput.background",
                "input.background",
                "input.foreground",
            ] {
                assert!(theme.color(key).is_some(), "{}: {key}", info.label);
            }
        }
    }

    #[test]
    fn focused_fill_falls_back_to_the_inactive_color() {
        let mut c = EditorColors::from_theme(&ColorTheme::default());
        let (a, b) = (Color::hex(0x11_1111), Color::hex(0x22_2222));
        c.line_highlight_background = Some(a);
        c.inactive_line_highlight_background = Some(b);
        assert_eq!(c.line_highlight_fill(true), Some(a));
        assert_eq!(c.line_highlight_fill(false), Some(b));
        c.line_highlight_background = None;
        assert_eq!(c.line_highlight_fill(true), Some(b));
        c.inactive_line_highlight_background = None;
        assert_eq!(c.line_highlight_fill(true), None);
        assert_eq!(c.line_highlight_fill(false), None);
    }

    // spec: editor-view/current-line-highlight
    #[test]
    fn line_highlight_follows_the_theming_participant() {
        let dark2026 = EditorColors::from_theme(&ColorTheme::default());
        assert_eq!(
            dark2026.line_highlight_background,
            Some(Color::hex(0x24_2526))
        );
        assert_eq!(dark2026.line_highlight_border, None);
        assert_eq!(dark2026.line_highlight_border_width, 2.0);
        let modern = EditorColors::from_theme(&ColorTheme::load("Dark Modern").unwrap());
        assert_eq!(modern.line_highlight_background, None);
        assert_eq!(modern.line_highlight_border, Some(Color::hex(0x28_2828)));
        for info in nuce_syntax::theme::builtin_themes() {
            let theme = ColorTheme::load(&info.label).unwrap();
            let c = EditorColors::from_theme(&theme);
            let hc = matches!(theme.theme_type(), ThemeType::HcDark | ThemeType::HcLight);
            assert_eq!(c.line_highlight_border_width, if hc { 1.0 } else { 2.0 });
        }
    }
}
