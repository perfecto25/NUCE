//! The color registry defaults for the keys the editor and the interim Go to Line box read,
//! per theme type, evaluated as VS Code 1.149.0 does.
//!
//! A registry default is a color, `null`, the id of another color key (resolved against the
//! active theme, so a theme's own `foreground` or `editorWidget.background` shows through), or
//! `transparent(key, factor)`. Constant colors and constant `transparent(...)` results are
//! written out by hand. The line cited on each entry is in the 1.149.0 tag of the named file.
//! Each entry lists its four defaults in the order dark, light, hcDark, hcLight.

use crate::color::Color;

use super::ThemeType;

#[derive(Clone, Copy, Debug)]
pub(super) enum ColorDefault {
    /// `null`: no default.
    Unset,
    /// `#RRGGBB` or `#RRGGBBAA`.
    Hex(&'static str),
    /// The id of another registered color, resolved against the theme.
    Ref(&'static str),
    /// `transparent(<key>, factor)`.
    Transparent(&'static str, f64),
}

use ColorDefault::{Hex, Ref, Transparent, Unset};

/// Source files, for the line citations below.
/// - editorColors.ts: `src/vs/platform/theme/common/colors/editorColors.ts`
/// - editorColorRegistry.ts: `src/vs/editor/common/core/editorColorRegistry.ts`
/// - baseColors.ts, inputColors.ts, miscColors.ts, quickpickColors.ts: same folder as editorColors.ts
const TABLE: &[(&str, [ColorDefault; 4])] = &[
    // editorColors.ts:19 { light: '#ffffff', dark: '#1E1E1E', hcDark: Color.black, hcLight: Color.white }
    (
        "editor.background",
        [
            Hex("#1E1E1E"),
            Hex("#FFFFFF"),
            Hex("#000000"),
            Hex("#FFFFFF"),
        ],
    ),
    // editorColors.ts:23 { light: '#333333', dark: '#BBBBBB', hcDark: Color.white, hcLight: foreground }
    (
        "editor.foreground",
        [
            Hex("#BBBBBB"),
            Hex("#333333"),
            Hex("#FFFFFF"),
            Ref("foreground"),
        ],
    ),
    // editorColorRegistry.ts:30 { dark: '#858585', light: '#237893', hcDark: Color.white, hcLight: '#292929' }
    (
        "editorLineNumber.foreground",
        [
            Hex("#858585"),
            Hex("#237893"),
            Hex("#FFFFFF"),
            Hex("#292929"),
        ],
    ),
    // editorColorRegistry.ts:50 the deprecated key `editorActiveLineNumber.foreground`
    (
        "editorLineNumber.activeForeground",
        [
            Ref("editorActiveLineNumber.foreground"),
            Ref("editorActiveLineNumber.foreground"),
            Ref("editorActiveLineNumber.foreground"),
            Ref("editorActiveLineNumber.foreground"),
        ],
    ),
    // editorColorRegistry.ts:49 { dark: '#c6c6c6', light: '#0B216F', hcDark: activeContrastBorder, hcLight: activeContrastBorder }
    (
        "editorActiveLineNumber.foreground",
        [
            Hex("#C6C6C6"),
            Hex("#0B216F"),
            Ref("contrastActiveBorder"),
            Ref("contrastActiveBorder"),
        ],
    ),
    // editorColorRegistry.ts:22 { dark: '#AEAFAD', light: Color.black, hcDark: Color.white, hcLight: '#0F4A85' }
    (
        "editorCursor.foreground",
        [
            Hex("#AEAFAD"),
            Hex("#000000"),
            Hex("#FFFFFF"),
            Hex("#0F4A85"),
        ],
    ),
    // editorColors.ts:121 { light: '#ADD6FF', dark: '#264F78', hcDark: '#f3f518', hcLight: '#0F4A85' }
    (
        "editor.selectionBackground",
        [
            Hex("#264F78"),
            Hex("#ADD6FF"),
            Hex("#F3F518"),
            Hex("#0F4A85"),
        ],
    ),
    // editorColors.ts:129 transparent(editorSelectionBackground, 0.5), hcDark 0.7
    (
        "editor.inactiveSelectionBackground",
        [
            Transparent("editor.selectionBackground", 0.5),
            Transparent("editor.selectionBackground", 0.5),
            Transparent("editor.selectionBackground", 0.7),
            Transparent("editor.selectionBackground", 0.5),
        ],
    ),
    // editorColorRegistry.ts:16 { dark: '#282828', light: '#eeeeee', hcDark: '#f38518', hcLight: contrastBorder }
    (
        "editor.lineHighlightBorder",
        [
            Hex("#282828"),
            Hex("#EEEEEE"),
            Hex("#F38518"),
            Ref("contrastBorder"),
        ],
    ),
    // editorColorRegistry.ts:14 null
    (
        "editor.lineHighlightBackground",
        [Unset, Unset, Unset, Unset],
    ),
    // editorColorRegistry.ts:15 editorLineHighlight (`editor.lineHighlightBackground`)
    (
        "editor.inactiveLineHighlightBackground",
        [
            Ref("editor.lineHighlightBackground"),
            Ref("editor.lineHighlightBackground"),
            Ref("editor.lineHighlightBackground"),
            Ref("editor.lineHighlightBackground"),
        ],
    ),
    // editorColorRegistry.ts:35 deprecatedEditorIndentGuides (`editorIndentGuide.background`)
    (
        "editorIndentGuide.background1",
        [
            Ref("editorIndentGuide.background"),
            Ref("editorIndentGuide.background"),
            Ref("editorIndentGuide.background"),
            Ref("editorIndentGuide.background"),
        ],
    ),
    // editorColorRegistry.ts:32 editorWhitespaces (`editorWhitespace.foreground`)
    (
        "editorIndentGuide.background",
        [
            Ref("editorWhitespace.foreground"),
            Ref("editorWhitespace.foreground"),
            Ref("editorWhitespace.foreground"),
            Ref("editorWhitespace.foreground"),
        ],
    ),
    // editorColorRegistry.ts:42 deprecatedEditorActiveIndentGuides (`editorIndentGuide.activeBackground`)
    (
        "editorIndentGuide.activeBackground1",
        [
            Ref("editorIndentGuide.activeBackground"),
            Ref("editorIndentGuide.activeBackground"),
            Ref("editorIndentGuide.activeBackground"),
            Ref("editorIndentGuide.activeBackground"),
        ],
    ),
    // editorColorRegistry.ts:33 editorWhitespaces (`editorWhitespace.foreground`)
    (
        "editorIndentGuide.activeBackground",
        [
            Ref("editorWhitespace.foreground"),
            Ref("editorWhitespace.foreground"),
            Ref("editorWhitespace.foreground"),
            Ref("editorWhitespace.foreground"),
        ],
    ),
    // editorColorRegistry.ts:28 { dark: '#e3e4e229', light: '#33333333', hcDark: '#e3e4e229', hcLight: '#CCCCCC' }
    (
        "editorWhitespace.foreground",
        [
            Hex("#E3E4E229"),
            Hex("#33333333"),
            Hex("#E3E4E229"),
            Hex("#CCCCCC"),
        ],
    ),
    // editorColorRegistry.ts:17 { dark: '#ffffff0b', light: '#fdff0033', hcDark: null, hcLight: null }
    (
        "editor.rangeHighlightBackground",
        [Hex("#FFFFFF0B"), Hex("#FDFF0033"), Unset, Unset],
    ),
    // miscColors.ts:56 { dark: #797979 transparent(0.4), light: #646464 transparent(0.4),
    //   hcDark: transparent(contrastBorder, 0.6), hcLight: transparent(contrastBorder, 0.4) }
    (
        "scrollbarSlider.background",
        [
            Hex("#79797966"),
            Hex("#64646466"),
            Transparent("contrastBorder", 0.6),
            Transparent("contrastBorder", 0.4),
        ],
    ),
    // miscColors.ts:60 { dark: #646464 transparent(0.7), light: #646464 transparent(0.7),
    //   hcDark: transparent(contrastBorder, 0.8), hcLight: transparent(contrastBorder, 0.8) }
    (
        "scrollbarSlider.hoverBackground",
        [
            Hex("#646464B3"),
            Hex("#646464B3"),
            Transparent("contrastBorder", 0.8),
            Transparent("contrastBorder", 0.8),
        ],
    ),
    // miscColors.ts:64 { dark: #BFBFBF transparent(0.4), light: #000000 transparent(0.6),
    //   hcDark: contrastBorder, hcLight: contrastBorder }
    (
        "scrollbarSlider.activeBackground",
        [
            Hex("#BFBFBF66"),
            Hex("#00000099"),
            Ref("contrastBorder"),
            Ref("contrastBorder"),
        ],
    ),
    // quickpickColors.ts:17 editorWidgetBackground (`editorWidget.background`)
    (
        "quickInput.background",
        [
            Ref("editorWidget.background"),
            Ref("editorWidget.background"),
            Ref("editorWidget.background"),
            Ref("editorWidget.background"),
        ],
    ),
    // editorColors.ts:49 { dark: '#252526', light: '#F3F3F3', hcDark: '#0C141F', hcLight: Color.white }
    (
        "editorWidget.background",
        [
            Hex("#252526"),
            Hex("#F3F3F3"),
            Hex("#0C141F"),
            Hex("#FFFFFF"),
        ],
    ),
    // editorColors.ts:347 { dark: null, light: null, hcDark: contrastBorder, hcLight: contrastBorder }
    (
        "widget.border",
        [Unset, Unset, Ref("contrastBorder"), Ref("contrastBorder")],
    ),
    // inputColors.ts:20 { dark: '#3C3C3C', light: Color.white, hcDark: Color.black, hcLight: Color.white }
    (
        "input.background",
        [
            Hex("#3C3C3C"),
            Hex("#FFFFFF"),
            Hex("#000000"),
            Hex("#FFFFFF"),
        ],
    ),
    // inputColors.ts:28 { dark: null, light: null, hcDark: contrastBorder, hcLight: contrastBorder }
    (
        "input.border",
        [Unset, Unset, Ref("contrastBorder"), Ref("contrastBorder")],
    ),
    // inputColors.ts:24 foreground
    (
        "input.foreground",
        [
            Ref("foreground"),
            Ref("foreground"),
            Ref("foreground"),
            Ref("foreground"),
        ],
    ),
    // baseColors.ts:13 { dark: '#CCCCCC', light: '#616161', hcDark: '#FFFFFF', hcLight: '#292929' }
    (
        "foreground",
        [
            Hex("#CCCCCC"),
            Hex("#616161"),
            Hex("#FFFFFF"),
            Hex("#292929"),
        ],
    ),
    // baseColors.ts:41 { light: null, dark: null, hcDark: '#6FC3DF', hcLight: '#0F4A85' }
    (
        "contrastBorder",
        [Unset, Unset, Hex("#6FC3DF"), Hex("#0F4A85")],
    ),
    // baseColors.ts:45 { light: null, dark: null, hcDark: focusBorder, hcLight: focusBorder }
    (
        "contrastActiveBorder",
        [Unset, Unset, Ref("focusBorder"), Ref("focusBorder")],
    ),
    // baseColors.ts:37 { dark: '#007FD4', light: '#0090F1', hcDark: '#F38518', hcLight: '#006BBD' }
    (
        "focusBorder",
        [
            Hex("#007FD4"),
            Hex("#0090F1"),
            Hex("#F38518"),
            Hex("#006BBD"),
        ],
    ),
];

/// The registry default of `key` for a theme type, or `None` when the key is not in the table
/// (callers treat that as "no default").
pub(super) fn default_for(key: &str, ty: ThemeType) -> Option<ColorDefault> {
    let slot = match ty {
        ThemeType::Dark => 0,
        ThemeType::Light => 1,
        ThemeType::HcDark => 2,
        ThemeType::HcLight => 3,
    };
    TABLE
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, defaults)| defaults[slot])
}

impl ColorDefault {
    /// A color default that needs no theme lookups.
    pub(super) fn constant(self) -> Option<Color> {
        match self {
            Hex(h) => Color::from_hex(h),
            _ => None,
        }
    }
}
