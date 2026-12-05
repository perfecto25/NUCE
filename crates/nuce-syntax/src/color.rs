//! A plain RGBA color and the font style flags that themes produce.
//!
//! `nuce-syntax` does not depend on `nuce-render`, so the editor maps these types to its own.

use std::ops::BitOr;

/// An 8-bit RGBA color. Alpha 255 is opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    /// An opaque color.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parses `#RGB`, `#RGBA`, `#RRGGBB` or `#RRGGBBAA` (any case), the forms VS Code's
    /// `Color.Format.CSS.parseHex` accepts.
    #[must_use]
    pub fn from_hex(hex: &str) -> Option<Self> {
        let digits = hex.strip_prefix('#')?;
        let nibble =
            |c: u8| -> Option<u8> { (c as char).to_digit(16).and_then(|d| u8::try_from(d).ok()) };
        let b = digits.as_bytes();
        let pair = |i: usize| -> Option<u8> { Some(nibble(b[i])? << 4 | nibble(b[i + 1])?) };
        let single = |i: usize| -> Option<u8> {
            let n = nibble(b[i])?;
            Some(n << 4 | n)
        };
        match b.len() {
            3 => Some(Self::rgb(single(0)?, single(1)?, single(2)?)),
            4 => Some(Self::rgba(single(0)?, single(1)?, single(2)?, single(3)?)),
            6 => Some(Self::rgb(pair(0)?, pair(2)?, pair(4)?)),
            8 => Some(Self::rgba(pair(0)?, pair(2)?, pair(4)?, pair(6)?)),
            _ => None,
        }
    }

    /// `#RRGGBB` when opaque, else `#RRGGBBAA`, in upper case.
    #[must_use]
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    /// The same color with its alpha multiplied by `factor` (VS Code's `Color.transparent`).
    /// The alpha is computed in floating point and rounded once, as `formatHexA` does.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0..=255
    pub fn transparent(self, factor: f64) -> Self {
        // `Math.round` rounds half up; VS Code rounds alpha to 3 decimals on parsing hex and
        // again in `transparent()`.
        let js_round = |x: f64| (x + 0.5).floor();
        let round3 = |x: f64| js_round(x * 1000.0) / 1000.0;
        let a = round3(round3(f64::from(self.a) / 255.0) * factor);
        Self {
            a: js_round(a * 255.0).clamp(0.0, 255.0) as u8,
            ..self
        }
    }
}

/// Font style flags (`FontStyle` in vscode-textmate, without `NotSet`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FontStyle(u8);

impl FontStyle {
    pub const NONE: Self = Self(0);
    pub const ITALIC: Self = Self(1);
    pub const BOLD: Self = Self(2);
    pub const UNDERLINE: Self = Self(4);
    pub const STRIKETHROUGH: Self = Self(8);

    /// From the 4 font style bits of token metadata; any other bit is ignored.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self((bits & 0b1111) as u8)
    }

    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    #[must_use]
    pub const fn italic(self) -> bool {
        self.0 & 1 != 0
    }

    #[must_use]
    pub const fn bold(self) -> bool {
        self.0 & 2 != 0
    }

    #[must_use]
    pub const fn underline(self) -> bool {
        self.0 & 4 != 0
    }

    #[must_use]
    pub const fn strikethrough(self) -> bool {
        self.0 & 8 != 0
    }
}

impl BitOr for FontStyle {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_forms() {
        assert_eq!(Color::from_hex("#abc"), Some(Color::rgb(0xaa, 0xbb, 0xcc)));
        assert_eq!(
            Color::from_hex("#abcd"),
            Some(Color::rgba(0xaa, 0xbb, 0xcc, 0xdd))
        );
        assert_eq!(
            Color::from_hex("#1E1E1E"),
            Some(Color::rgb(0x1e, 0x1e, 0x1e))
        );
        assert_eq!(Color::from_hex("#ffffff0b").unwrap().a, 0x0b);
        assert_eq!(Color::from_hex("ffffff"), None);
        assert_eq!(Color::from_hex("#ggg"), None);
        assert_eq!(Color::from_hex("#12345"), None);
        assert_eq!(Color::rgb(0x12, 0xab, 0).to_hex(), "#12AB00");
        assert_eq!(Color::rgba(1, 2, 3, 0x80).to_hex(), "#01020380");
    }

    #[test]
    fn transparent_rounds_like_js() {
        assert_eq!(Color::rgba(0, 0, 0, 21).transparent(0.5).a, 10);
        let c = Color::rgb(0x79, 0x79, 0x79);
        assert_eq!(c.transparent(0.4).a, 0x66);
        assert_eq!(c.transparent(0.7).a, 0xB3);
        assert_eq!(c.transparent(0.5).a, 0x80);
        assert_eq!(c.transparent(0.6).a, 0x99);
        assert_eq!(c.transparent(0.8).a, 0xCC);
    }
}
