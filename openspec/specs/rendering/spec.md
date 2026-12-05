# rendering Specification

## Purpose
Defines what Nuce's GPU renderer can draw and how it behaves: the drawing primitives every UI surface is built from (rectangles, borders, shaped text, icon-font glyphs), scale-factor correctness, on-demand redraw, offscreen rendering for golden tests, and fallback when no hardware GPU is available.

## Requirements

### Requirement: Solid rectangles and borders
The renderer SHALL draw axis-aligned filled rectangles and rectangles with 1-device-pixel-or-thicker borders in any sRGB color with alpha, positioned in logical pixels. Edges SHALL land on device-pixel boundaries, so a 1-logical-pixel border at scale factor 1.0 covers exactly one row or column of device pixels without anti-aliased bleed. This matches the crisp 1 px separators VS Code draws with CSS.

#### Scenario: Pixel-exact 1px border
- **WHEN** a 100×50 rectangle with a 1 px border of color #2B2B2B is rendered offscreen at scale factor 1.0 and position (10,10)
- **THEN** pixels in rows 10 and 59 and columns 10 and 109 within the rectangle's extent are exactly #2B2B2B, and the adjacent pixels outside it are the background color

#### Scenario: Alpha blending
- **WHEN** a rectangle of color rgba(255,0,0,0.5) is drawn over a #000000 background
- **THEN** the covered pixels are #800000 ±1 per channel

### Requirement: Shaped text rendering
The renderer SHALL draw UTF-8 text using a requested font family, size (logical px) and color, with complex-script shaping (ligatures, combining marks, right-to-left runs) and automatic fallback to system fonts for missing glyphs. Text SHALL be positioned on a baseline at sub-pixel horizontal precision.

#### Scenario: Golden text sample
- **WHEN** the golden text scene (Latin, CJK, Arabic, combining-mark and emoji samples in the default monospace and UI fonts at 13 px and 14 px) is rendered offscreen at scale factors 1.0 and 2.0
- **THEN** each output image matches its committed golden image within the golden-test tolerance

#### Scenario: Missing glyph fallback
- **WHEN** a string contains a character absent from the requested font but present in an installed system font
- **THEN** the character is drawn with the fallback font rather than as a missing-glyph box

### Requirement: Icon font glyphs
The renderer SHALL draw single glyphs from a bundled icon font (codicons) by code point, at a given size and color, centered in a given box. This is how VS Code renders its UI icons.

#### Scenario: Codicon draw
- **WHEN** the codicon `files` glyph (code point taken from the bundled codicon name→code-point mapping) is drawn at 24 px in #CCCCCC centered in a 48×48 box offscreen
- **THEN** the output matches the committed golden image within tolerance

### Requirement: Scale-factor correctness
All drawing SHALL be expressed in logical pixels and rasterized at the window's current scale factor. Text and icons SHALL be re-rasterized at the new scale instead of being bitmap-scaled.

#### Scenario: HiDPI rendering
- **WHEN** the same scene is rendered at scale factors 1.0, 1.5 and 2.0
- **THEN** the output images have physical sizes of 1×, 1.5× and 2× the logical size, and each matches its own golden image (none is a resampled copy of another)

### Requirement: On-demand redraw
The renderer SHALL present a new frame only when content, size, scale factor or visibility has changed, or when an animation is active. When nothing changes, no frames SHALL be rendered.

#### Scenario: Idle window renders no frames
- **WHEN** the window has been shown and no input, resize or content change happens for 2 seconds
- **THEN** the frame counter increases by 0 during that period

### Requirement: Offscreen rendering
The renderer SHALL render any scene to an in-memory RGBA8 sRGB image of a given physical size without creating a window, so golden tests run headless.

#### Scenario: Headless render
- **WHEN** a test renders a scene offscreen in an environment with no display server
- **THEN** it gets an image of the requested size, and the test process creates no window

### Requirement: GPU fallback
If no hardware GPU adapter is available, the renderer SHALL fall back to a software adapter when one exists. If no adapter exists at all, the application SHALL exit with code 1 and a stderr message saying that no compatible graphics adapter was found, instead of panicking.

#### Scenario: Software adapter fallback
- **WHEN** the application starts where only a software adapter is available (for example Mesa llvmpipe/lavapipe or WARP)
- **THEN** the window opens and renders normally using that adapter

#### Scenario: No adapter
- **WHEN** the application starts where no adapter is available
- **THEN** it exits with code 1, and stderr contains "no compatible graphics adapter"

### Requirement: Default fonts without a full font scan
With no user configuration, the renderer SHALL use VS Code's per-platform default font families. These mirror VS Code's `editor.fontFamily` and workbench UI font defaults:
- Monospace (editor): Linux `Droid Sans Mono`, then `monospace`; macOS `Menlo`, then `Monaco`, then `Courier New`; Windows `Consolas`, then `Courier New`.
- UI: Linux `system-ui`, then `Ubuntu`, then `Droid Sans`, then `sans-serif`; macOS the system UI font (SF); Windows `Segoe WPC`, then `Segoe UI`.

Each default SHALL be resolved by a targeted lookup of those family names through the platform font service, without enumerating all installed fonts. When none of a default's families is installed, the bundled `Droid Sans Mono` font SHALL be used. Enumeration of all system fonts SHALL happen only lazily, when a glyph is missing from every loaded font.

#### Scenario: Platform default is installed
- **WHEN** Nuce starts and the first family in the platform's monospace default list is installed
- **THEN** monospace text is shaped with that installed family, and no full system font enumeration has happened by the time the first frame is presented

#### Scenario: Platform default missing
- **WHEN** Nuce starts and none of the platform's default monospace or UI families can be found
- **THEN** that text is shaped with the bundled `Droid Sans Mono`, and the first presented frame contains the text (no missing glyphs, no deferred redraw for fonts)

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
