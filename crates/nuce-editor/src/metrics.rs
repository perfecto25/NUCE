//! Font metrics measured once per font/size/scale.

use crate::options::EditorOptions;
use nuce_render::Fonts;

/// Measured widths and the effective line height, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub line_height: f64,
    /// Advance of `x` (`typicalHalfwidthCharacterWidth`).
    pub typical_halfwidth: f64,
    /// Largest advance of `0`..`9` (`maxDigitWidth`).
    pub max_digit_width: f64,
    pub space_width: f64,
}

impl FontMetrics {
    /// Builds metrics from already measured advances (lets layout tests avoid fonts).
    #[must_use]
    pub fn from_advances(line_height: f64, x: f64, digits: &[f64], space: f64) -> Self {
        Self {
            line_height,
            typical_halfwidth: x,
            max_digit_width: digits.iter().copied().fold(0.0, f64::max),
            space_width: space,
        }
    }

    /// Measures through the font system at `font_size * scale` physical pixels, reporting
    /// logical pixels.
    pub fn measure(fonts: &mut Fonts, options: &EditorOptions, scale: f32) -> Self {
        let family = options
            .font_family
            .first()
            .map_or("monospace", String::as_str)
            .to_owned();
        #[allow(clippy::cast_possible_truncation)]
        let px = options.font_size as f32 * scale;
        let mut advance = |text: &str| -> f64 {
            let adv = fonts.glyph_advances(text, &family, px);
            f64::from(adv.first().copied().unwrap_or(0.0)) / f64::from(scale)
        };
        let x = advance("x");
        let digits: Vec<f64> = ('0'..='9').map(|c| advance(&c.to_string())).collect();
        let space = advance(" ");
        Self::from_advances(options.effective_line_height(), x, &digits, space)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nuce_render::{FontConfig, FontLoader};

    // spec: editor-view/editor-options-and-font-metrics
    #[test]
    fn max_digit_width_is_the_largest_digit_advance() {
        let m = FontMetrics::from_advances(19.0, 8.4, &[8.0, 8.4, 8.2], 8.4);
        assert_eq!(m.max_digit_width, 8.4);
        assert_eq!(m.typical_halfwidth, 8.4);
    }

    // spec: editor-view/editor-options-and-font-metrics
    #[test]
    fn measures_through_the_font_system() {
        let mut fonts = FontLoader::spawn(FontConfig::default()).join(None);
        let o = EditorOptions::default();
        let m = FontMetrics::measure(&mut fonts, &o, 1.0);
        assert!(m.typical_halfwidth > 4.0 && m.typical_halfwidth < 14.0);
        assert!(m.max_digit_width >= m.typical_halfwidth * 0.5);
        assert!(m.space_width > 0.0);
        let m2 = FontMetrics::measure(&mut fonts, &o, 2.0);
        assert!((m2.typical_halfwidth - m.typical_halfwidth).abs() < 0.5);
    }
}
