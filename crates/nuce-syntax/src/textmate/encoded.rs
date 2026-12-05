// Ported from vscode-textmate `src/encodedTokenAttributes.ts` (MIT, Copyright (c) Microsoft
// Corporation), at commit faa1ee7b.

//! Encoded token metadata: the 32-bit value that describes a token's language, standard token
//! type, font style and colors, with VS Code's exact bit layout.
//!
//! ```text
//!     3322 2222 2222 1111 1111 1100 0000 0000
//!     1098 7654 3210 9876 5432 1098 7654 3210
//!     bbbb bbbb ffff ffff fFFF FBTT LLLL LLLL
//!  L = language id (8 bits)       T = standard token type (2 bits)
//!  B = balanced brackets (1 bit, reserved, never set here)
//!  F = font style (4 bits)        f = foreground color id (9 bits)
//!  b = background color id (8 bits)
//! ```

/// `StandardTokenType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandardTokenType {
    Other = 0,
    Comment = 1,
    String = 2,
    RegEx = 3,
}

/// Font style bit flags (`FontStyle` in vscode-textmate). `NOT_SET` is -1.
pub mod font_style {
    pub const NOT_SET: i32 = -1;
    pub const NONE: i32 = 0;
    pub const ITALIC: i32 = 1;
    pub const BOLD: i32 = 2;
    pub const UNDERLINE: i32 = 4;
    pub const STRIKETHROUGH: i32 = 8;
}

const LANGUAGEID_MASK: u32 = 0b0000_0000_0000_0000_0000_0000_1111_1111;
const TOKEN_TYPE_MASK: u32 = 0b0000_0000_0000_0000_0000_0011_0000_0000;
const FONT_STYLE_MASK: u32 = 0b0000_0000_0000_0000_0111_1000_0000_0000;
const FOREGROUND_MASK: u32 = 0b0000_0000_1111_1111_1000_0000_0000_0000;
const BACKGROUND_MASK: u32 = 0b1111_1111_0000_0000_0000_0000_0000_0000;

const LANGUAGEID_OFFSET: u32 = 0;
const TOKEN_TYPE_OFFSET: u32 = 8;
const FONT_STYLE_OFFSET: u32 = 11;
const FOREGROUND_OFFSET: u32 = 15;
const BACKGROUND_OFFSET: u32 = 24;

/// The default foreground color id (`ColorId.DefaultForeground`).
pub const DEFAULT_FOREGROUND_ID: u32 = 1;
/// The default background color id (`ColorId.DefaultBackground`).
pub const DEFAULT_BACKGROUND_ID: u32 = 2;

#[must_use]
pub fn language_id(attrs: u32) -> u32 {
    (attrs & LANGUAGEID_MASK) >> LANGUAGEID_OFFSET
}

#[must_use]
pub fn token_type(attrs: u32) -> StandardTokenType {
    match (attrs & TOKEN_TYPE_MASK) >> TOKEN_TYPE_OFFSET {
        1 => StandardTokenType::Comment,
        2 => StandardTokenType::String,
        3 => StandardTokenType::RegEx,
        _ => StandardTokenType::Other,
    }
}

#[must_use]
pub fn font_style_of(attrs: u32) -> i32 {
    ((attrs & FONT_STYLE_MASK) >> FONT_STYLE_OFFSET) as i32
}

#[must_use]
pub fn foreground(attrs: u32) -> u32 {
    (attrs & FOREGROUND_MASK) >> FOREGROUND_OFFSET
}

#[must_use]
pub fn background(attrs: u32) -> u32 {
    (attrs & BACKGROUND_MASK) >> BACKGROUND_OFFSET
}

/// Updates the fields of `attrs`. A `language_id` of 0, a `None` token type, a `font_style` of
/// `NOT_SET` or a color of 0 leave the corresponding field as it is.
#[must_use]
pub fn set(
    attrs: u32,
    language: u32,
    token: Option<StandardTokenType>,
    font: i32,
    fg: u32,
    bg: u32,
) -> u32 {
    let mut l = language_id(attrs);
    let mut t = token_type(attrs) as u32;
    let mut f = font_style_of(attrs) as u32;
    let mut fgc = foreground(attrs);
    let mut bgc = background(attrs);
    if language != 0 {
        l = language;
    }
    if let Some(tt) = token {
        t = tt as u32;
    }
    if font != font_style::NOT_SET {
        f = font as u32;
    }
    if fg != 0 {
        fgc = fg;
    }
    if bg != 0 {
        bgc = bg;
    }
    (l << LANGUAGEID_OFFSET)
        | (t << TOKEN_TYPE_OFFSET)
        | (f << FONT_STYLE_OFFSET)
        | (fgc << FOREGROUND_OFFSET)
        | (bgc << BACKGROUND_OFFSET)
}

/// The metadata of VS Code's `nullTokenizeEncoded`: the language, the `Other` token type, no
/// font style and the default foreground and background colors.
#[must_use]
pub fn null_token(language: u32) -> u32 {
    (language << LANGUAGEID_OFFSET)
        | ((StandardTokenType::Other as u32) << TOKEN_TYPE_OFFSET)
        | ((font_style::NONE as u32) << FONT_STYLE_OFFSET)
        | (DEFAULT_FOREGROUND_ID << FOREGROUND_OFFSET)
        | (DEFAULT_BACKGROUND_ID << BACKGROUND_OFFSET)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(v: u32, l: u32, t: StandardTokenType, f: i32, fg: u32, bg: u32) {
        assert_eq!(language_id(v), l);
        assert_eq!(token_type(v), t);
        assert_eq!(font_style_of(v), f);
        assert_eq!(foreground(v), fg);
        assert_eq!(background(v), bg);
    }

    #[test]
    fn set_and_overwrite_fields() {
        let style = font_style::UNDERLINE | font_style::BOLD;
        let mut v = set(0, 1, Some(StandardTokenType::RegEx), style, 101, 102);
        check(v, 1, StandardTokenType::RegEx, style, 101, 102);
        v = set(v, 2, None, font_style::NOT_SET, 0, 0);
        check(v, 2, StandardTokenType::RegEx, style, 101, 102);
        v = set(
            v,
            0,
            Some(StandardTokenType::Comment),
            font_style::NOT_SET,
            0,
            0,
        );
        check(v, 2, StandardTokenType::Comment, style, 101, 102);
        v = set(v, 0, None, font_style::NONE, 0, 0);
        check(v, 2, StandardTokenType::Comment, 0, 101, 102);
        v = set(v, 0, None, font_style::NOT_SET, 5, 7);
        check(v, 2, StandardTokenType::Comment, 0, 5, 7);
    }

    #[test]
    fn max_values() {
        let style = font_style::BOLD | font_style::ITALIC | font_style::UNDERLINE;
        let v = set(0, 255, Some(StandardTokenType::RegEx), style, 511, 254);
        check(v, 255, StandardTokenType::RegEx, style, 511, 254);
    }

    #[test]
    fn null_token_layout() {
        let v = null_token(3);
        check(v, 3, StandardTokenType::Other, 0, 1, 2);
    }
}
