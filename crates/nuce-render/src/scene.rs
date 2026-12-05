//! The flat scene API: everything is expressed in logical pixels.

use std::ops::Range;

/// An sRGB color with straight (non-premultiplied) alpha, 8 bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color::rgba(0, 0, 0, 0);

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }

    /// An opaque color from `0xRRGGBB`.
    #[allow(clippy::cast_possible_truncation)] // each channel is masked to one byte by the shift
    pub const fn hex(rgb: u32) -> Self {
        Self::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    pub(crate) fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// An axis-aligned rectangle in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
}

/// Font family, size and color of a text run.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    /// A family name, or the generic `"monospace"` / `"sans-serif"`.
    pub family: String,
    /// Font size in logical pixels.
    pub size: f32,
    pub color: Color,
}

impl TextStyle {
    pub fn new(family: impl Into<String>, size: f32, color: Color) -> Self {
        Self {
            family: family.into(),
            size,
            color,
        }
    }
}

/// The style of one byte range of a styled text run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // the four independent flags the spec defines
pub struct SpanStyle {
    pub color: Color,
    /// Weight 700; the regular face when the family has no bold face.
    pub bold: bool,
    /// The family's italic style; the regular face when it has none.
    pub italic: bool,
    /// A line in `color` at the font's underline position.
    pub underline: bool,
    /// A line in `color` at half the x-height.
    pub strikethrough: bool,
}

impl SpanStyle {
    /// A plain span: `color`, no bold, italic or decorations.
    pub const fn new(color: Color) -> Self {
        Self {
            color,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
        }
    }
}

/// One draw command of a [`Scene`], in painter's order (see [`Scene::commands`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Rect {
        rect: Rect,
        fill: Color,
        border: Color,
        border_width: f32,
    },
    Text {
        x: f32,
        baseline: f32,
        text: String,
        style: TextStyle,
    },
    /// A text run with per-byte-range styles, shaped once. See [`Scene::styled_text`].
    StyledText {
        x: f32,
        baseline: f32,
        text: String,
        family: String,
        size: f32,
        spans: Vec<(Range<usize>, SpanStyle)>,
    },
    Icon {
        code_point: char,
        bounds: Rect,
        size: f32,
        color: Color,
    },
}

/// A painter's-order list of primitives plus a background color.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub background: Color,
    pub(crate) items: Vec<Item>,
}

impl Scene {
    pub fn new(background: Color) -> Self {
        Self {
            background,
            items: Vec::new(),
        }
    }

    /// The draw commands so far, in painter's order (read-only; for tests and tools).
    pub fn commands(&self) -> &[Item] {
        &self.items
    }

    /// A filled rectangle.
    pub fn rect(&mut self, rect: Rect, color: Color) -> &mut Self {
        self.items.push(Item::Rect {
            rect,
            fill: color,
            border: Color::TRANSPARENT,
            border_width: 0.0,
        });
        self
    }

    /// A border only (the inside is left untouched). `width` is in logical pixels and is at
    /// least one device pixel.
    pub fn border(&mut self, rect: Rect, width: f32, color: Color) -> &mut Self {
        self.items.push(Item::Rect {
            rect,
            fill: Color::TRANSPARENT,
            border: color,
            border_width: width,
        });
        self
    }

    /// A filled rectangle with a border.
    pub fn rect_with_border(
        &mut self,
        rect: Rect,
        fill: Color,
        border_width: f32,
        border: Color,
    ) -> &mut Self {
        self.items.push(Item::Rect {
            rect,
            fill,
            border,
            border_width,
        });
        self
    }

    /// A line of UTF-8 text starting at `x` on the baseline `baseline` (logical pixels).
    pub fn text(&mut self, x: f32, baseline: f32, text: &str, style: &TextStyle) -> &mut Self {
        self.items.push(Item::Text {
            x,
            baseline,
            text: text.to_owned(),
            style: style.clone(),
        });
        self
    }

    /// A line of UTF-8 text with per-byte-range styles, shaped as one run starting at `x` on the
    /// baseline `baseline` (logical pixels).
    ///
    /// `spans` must be sorted by start, non-overlapping, on char boundaries of `text`, and must
    /// cover all of `text` (checked with `debug_assert!`). In release builds, bytes no span
    /// covers are drawn in the first span's color, undecorated and in the regular face; with no
    /// spans nothing is drawn.
    pub fn styled_text(
        &mut self,
        x: f32,
        baseline: f32,
        text: &str,
        family: &str,
        size: f32,
        spans: &[(Range<usize>, SpanStyle)],
    ) -> &mut Self {
        debug_assert!(
            spans_are_valid(text, spans),
            "styled_text spans must be sorted, non-overlapping, on char boundaries and cover the text"
        );
        self.items.push(Item::StyledText {
            x,
            baseline,
            text: text.to_owned(),
            family: family.to_owned(),
            size,
            spans: spans.to_vec(),
        });
        self
    }

    /// A single codicon glyph (see [`crate::codicon`]) of the given size, centered in `bounds`.
    pub fn icon(&mut self, code_point: char, bounds: Rect, size: f32, color: Color) -> &mut Self {
        self.items.push(Item::Icon {
            code_point,
            bounds,
            size,
            color,
        });
        self
    }
}

fn spans_are_valid(text: &str, spans: &[(Range<usize>, SpanStyle)]) -> bool {
    let mut pos = 0;
    for (r, _) in spans {
        if r.start != pos || r.end < r.start || !text.is_char_boundary(r.end) {
            return false;
        }
        pos = r.end;
    }
    pos == text.len()
}
