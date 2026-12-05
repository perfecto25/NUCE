# Spec Delta

## ADDED Requirements

### Requirement: Styled text runs
The renderer SHALL draw a text run that has per-byte-range styles. Each range sets a color and any combination of bold, italic, underline and strikethrough. The whole run SHALL be shaped once, so that glyph positions do not depend on where style ranges begin or end, except where a bold or italic face has different advances. Bold SHALL use weight 700 and italic SHALL use the italic style of the requested family. When the family has no such face, the regular face SHALL be used. Underline and strikethrough SHALL be drawn as lines in the range's color, at least one device pixel thick, at the font's underline position and at half the x-height respectively.

#### Scenario: Ranges colored without reshaping
- **WHEN** the monospace run `let x = "hi";` is drawn with `let` in one color, `"hi"` in a second and the rest in a third
- **THEN** each glyph is drawn in its range's color, and every glyph's x position equals its position when the run is drawn in one color

#### Scenario: Golden styled text
- **WHEN** the golden styled-text scene (regular, bold, italic, bold italic, underline and strikethrough ranges in the vendored test fonts at 14 px) is rendered offscreen at scale factors 1.0 and 2.0
- **THEN** each output matches its committed golden image within the golden-test tolerance

#### Scenario: Missing italic face falls back
- **WHEN** an italic range is drawn in a family that has no italic face
- **THEN** the glyphs are drawn with the regular face in the range's color, and nothing is missing
