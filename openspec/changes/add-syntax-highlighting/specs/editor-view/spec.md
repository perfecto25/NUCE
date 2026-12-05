# Spec Delta

## MODIFIED Requirements

### Requirement: Viewport-only text rendering
The editor SHALL build draw commands only for the view lines that intersect the viewport. It SHALL draw each such line's text in the editor font, at `contentLeft` − `scrollLeft`, with each line `lineHeight` tall and the text vertically centered in it. Each line SHALL be drawn as one styled run whose ranges follow the line's tokens. Each token's range SHALL use the foreground color and font style that the active color theme resolves for it (see `syntax-highlighting`), whether the tokens are accurate or heuristic. Text on a line that has no tokens, or in a document without a tokenizer, SHALL be drawn in `editor.foreground`. Tab characters SHALL advance to the next multiple of `tabSize` visible columns, measured in the width of a space. Characters past `stopRenderingLineAfter` in a line SHALL NOT be shaped or drawn (VS Code `editor.stopRenderingLineAfter`); a value of −1 means no limit.

#### Scenario: Only visible lines are drawn
- **WHEN** a 1,000,000-line document is shown in an editor 800 logical pixels tall with line height 19, scrolled so line 500,000 is the first visible line
- **THEN** the frame contains text draws only for lines 500,000 through 500,042 (43 lines), and no other line is shaped

#### Scenario: Tabs expand to tab stops
- **WHEN** line 0 is `"a\tb"` with tab size 4
- **THEN** `b` is drawn starting at visible column 4, that is `contentLeft` + 4 × the width of a space

#### Scenario: Long lines stop rendering
- **WHEN** a line has 50,000 characters and `stopRenderingLineAfter` is 10000
- **THEN** only its first 10,000 characters are shaped and drawn

#### Scenario: Tokens are drawn in theme colors
- **WHEN** the Rust line `fn main() {}` is shown, fully tokenized, with the default theme
- **THEN** the styled run's ranges for `fn`, `main` and `()` carry the colors that `Dark 2026` resolves for their tokens, and these equal the colors in VS Code's colorize results for the same scopes

#### Scenario: Untokenized lines use the editor foreground
- **WHEN** a TypeScript document is shown before its worker has posted any tokens, and a `plaintext` document is shown
- **THEN** every visible line is drawn with a single range in `editor.foreground`

#### Scenario: Tab expansion keeps token ranges aligned
- **WHEN** the line `\tlet a = 1;` is tokenized and drawn with tab size 4
- **THEN** the `let` range starts at visible column 4 and is drawn in the keyword color

### Requirement: Current line highlight
With `renderLineHighlight` = `line` and every selection empty, the editor SHALL highlight the content area of each line that holds a cursor, following the theming rules of VS Code's `CurrentLineHighlightOverlay`. When any selection is non-empty, no current-line highlight is drawn (`_shouldRenderInContent`). The highlight has two parts:
- **Background:** the content area SHALL be filled with `editor.lineHighlightBackground` while the editor is focused and the theme resolves that key. Otherwise it SHALL be filled with `editor.inactiveLineHighlightBackground` (which defaults to `editor.lineHighlightBackground`) when that resolves; this mirrors VS Code's CSS precedence, so a theme that defines only the inactive color shows it while focused too. With word wrap, every visible view line of the cursor's model line SHALL be filled (VS Code `prepareRender`, first pass).
- **Border:** when `editor.lineHighlightBackground` is unresolved or fully transparent, or the theme itself defines `editor.lineHighlightBorder`, a border in `editor.lineHighlightBorder` SHALL be drawn around the line's content area (the `current-line-exact` rule). It is 2 logical pixels wide, or 1 for high-contrast theme types, and it is drawn only around the view line that holds the cursor, not around wrapped continuation rows (`current-line-exact`).

#### Scenario: Background highlight in Dark 2026
- **WHEN** the cursor is at `(2,0)` with an empty selection in a focused editor with the default theme, and the frame is rendered
- **THEN** line 2's content area is filled with `#242526` and no border is drawn

#### Scenario: Highlight around the cursor line
- **WHEN** the cursor is at `(2,0)` with an empty selection, the theme is `Dark Modern`, and the frame is rendered
- **THEN** the top two and bottom two pixel rows of line 2's content area are `editor.lineHighlightBorder` (`#282828`, the registry default)

#### Scenario: Wrapped cursor line is filled on every row
- **WHEN** word wrap is at column 10, line 0 is `aaaa bbbb cccc dddd` (two view lines), the cursor is at `(0,0)` with an empty selection, and the theme is the default
- **THEN** both view lines of line 0 are filled with `#242526`; with the `Dark Modern` theme, only the first view line gets the border

#### Scenario: Non-empty selection hides the highlight
- **WHEN** a selection `(2,0)–(2,1)` exists
- **THEN** no line has a current-line highlight

## ADDED Requirements

### Requirement: Editor colors from the color theme
Every color the editor paints with SHALL be read from the active color theme by its VS Code color key: `editor.background`, `editor.foreground`, `editorLineNumber.foreground`, `editorLineNumber.activeForeground`, `editorCursor.foreground`, `editor.selectionBackground`, `editor.inactiveSelectionBackground`, `editor.lineHighlightBorder`, `editor.lineHighlightBackground`, `editor.inactiveLineHighlightBackground`, `editorIndentGuide.background1`, `editorIndentGuide.activeBackground1`, `editor.rangeHighlightBackground`, `scrollbarSlider.background`, `scrollbarSlider.hoverBackground`, `scrollbarSlider.activeBackground`, and the interim Go to Line box's `quickInput.background`, `widget.border`, `input.background`, `input.border`, `input.foreground`. A key missing from the theme SHALL take VS Code's color-registry default for the theme's type. The default theme SHALL be `Dark 2026`.

#### Scenario: Default theme colors
- **WHEN** an editor is created with default options
- **THEN** its background is `#121314` and its text foreground is `#BBBEBF` (Dark 2026)

#### Scenario: Another theme
- **WHEN** an editor is created with the `Dark Modern` theme
- **THEN** its background is `#1F1F1F`, its foreground is `#CCCCCC`, and its line-number foreground is `#6E7681`

#### Scenario: Golden editor with highlighting
- **WHEN** the golden editor scene shows the vendored Rust colorize fixture, fully tokenized, with default options and the default theme, and is rendered offscreen
- **THEN** it matches its committed golden image within tolerance, and the existing editor goldens, regenerated for Dark 2026, match theirs
